// Disposable D3D11 source for P03. No screen or audio capture.
#define NOMINMAX
#include <windows.h>
#include <d3d11_1.h>
#include <dxgi1_6.h>
#include <wrl/client.h>
#include <bit>
#include <cstdio>
#include <vector>
#include <algorithm>
using Microsoft::WRL::ComPtr;
using Tick = long long;
static Tick now() { LARGE_INTEGER t; QueryPerformanceCounter(&t); return t.QuadPart; }
static void check(HRESULT hr) {
    if (FAILED(hr)) { fprintf(stderr,"D3D failure 0x%08lx\n",hr); exit(2); }
}
struct Row { int slot; Tick deadline, before, after; HRESULT hr; };
int wmain(int argc, wchar_t** argv) {
    const bool geometry = argc == 6 && wcscmp(argv[4], L"--geometry") == 0;
    const bool interruption = argc==5 && !wcscmp(argv[4],L"--interruption");
    if (!interruption && !geometry && argc != 4 && (argc != 5 || wcscmp(argv[4], L"--levels") != 0)) return 1;
    const int hz = _wtoi(argv[1]), seconds = _wtoi(argv[2]);
    if ((hz != 120 && hz != 240) || seconds < 1 || seconds > 240) return 1;
    SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    const int w = geometry ? _wtoi(argv[5]) :
        (GetSystemMetrics(SM_CXSCREEN)>=2240 && GetSystemMetrics(SM_CYSCREEN)>=1260 ? 2240 : 1280);
    const int h = geometry ? 1440 : w*9/16;
    if (geometry && w != 2560 && w != 2293 && w != 1920) return 1;
    const auto instance = GetModuleHandle(nullptr);
    WNDCLASSW wc{}; wc.lpfnWndProc = DefWindowProcW; wc.hInstance = instance;
    wc.lpszClassName = L"VesperMotionSource";
    if (!RegisterClassW(&wc)) return 2;
    HWND window = CreateWindowExW(WS_EX_NOACTIVATE,wc.lpszClassName,L"Vesper motion counter",
        interruption ? WS_OVERLAPPEDWINDOW : WS_POPUP,0,0,w,h,nullptr,nullptr,instance,nullptr);
    if(!window) return 2;
    DXGI_SWAP_CHAIN_DESC desc{};
    desc.BufferDesc.Width=w; desc.BufferDesc.Height=h;
    desc.BufferDesc.Format=DXGI_FORMAT_B8G8R8A8_UNORM;
    desc.SampleDesc.Count=1; desc.BufferUsage=DXGI_USAGE_RENDER_TARGET_OUTPUT;
    desc.BufferCount=2; desc.OutputWindow=window; desc.Windowed=TRUE;
    desc.SwapEffect=DXGI_SWAP_EFFECT_FLIP_DISCARD;
    ComPtr<ID3D11Device> device; ComPtr<ID3D11DeviceContext> base;
    ComPtr<IDXGISwapChain> swap;
    check(D3D11CreateDeviceAndSwapChain(nullptr,D3D_DRIVER_TYPE_HARDWARE,nullptr,0,nullptr,0,
          D3D11_SDK_VERSION,&desc,&swap,&device,nullptr,&base));
    ComPtr<ID3D11DeviceContext1> ctx; check(base.As(&ctx));
    ComPtr<ID3D11Texture2D> texture; check(swap->GetBuffer(0,IID_PPV_ARGS(&texture)));
    ComPtr<ID3D11RenderTargetView> view; check(device->CreateRenderTargetView(texture.Get(),nullptr,&view));
    ComPtr<IDXGIDevice> dx; check(device.As(&dx)); ComPtr<IDXGIAdapter> adapter;
    check(dx->GetAdapter(&adapter)); DXGI_ADAPTER_DESC gpu{}; check(adapter->GetDesc(&gpu));
    DEVMODEW dm{}; dm.dmSize=sizeof(dm); EnumDisplaySettingsW(nullptr,ENUM_CURRENT_SETTINGS,&dm);
    printf("display=%lux%lu %luHz input=%dx%d luid=%lx:%lx\n",dm.dmPelsWidth,dm.dmPelsHeight,
        dm.dmDisplayFrequency,w,h,gpu.AdapterLuid.HighPart,gpu.AdapterLuid.LowPart);
    ShowWindow(window,SW_SHOWNOACTIVATE);
    ComPtr<IDXGIOutput> out; ComPtr<IDXGIOutput6> out6; DXGI_OUTPUT_DESC1 display{};
    if(SUCCEEDED(swap->GetContainingOutput(&out)) && SUCCEEDED(out.As(&out6)) &&
       SUCCEEDED(out6->GetDesc1(&display)))
        printf("DXGI colour space=%d bits=%u HDR10=%s\n",display.ColorSpace,display.BitsPerColor,
            display.ColorSpace==DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020?"yes":"no");
    FILE* file=nullptr;
    if(_wfopen_s(&file,argv[3],L"wx")) return 3;
    fprintf(file,"slot,deadline_qpc,before_qpc,after_qpc,hresult,frequency,hz\n");
    std::vector<Row> trace; trace.reserve(hz*seconds);
    LARGE_INTEGER frequency; QueryPerformanceFrequency(&frequency);
    const Tick f=frequency.QuadPart;
    HANDLE timer=CreateWaitableTimerExW(nullptr,nullptr,CREATE_WAITABLE_TIMER_HIGH_RESOLUTION,TIMER_ALL_ACCESS);
    if(!timer) return 4;
    printf("hwnd=%llu frequency=%lld\n",reinterpret_cast<unsigned long long>(window),f); fflush(stdout);
    // Like a game that draws nothing at first each time it comes back, or one
    // that Windows gives no pictures of.
    char dark[8]{}, hidden[2]{};
    GetEnvironmentVariableA("VESPER_COUNTER_DARK",dark,8);
    if (GetEnvironmentVariableA("VESPER_COUNTER_HIDDEN",hidden,2)) SetWindowDisplayAffinity(window,WDA_EXCLUDEFROMCAPTURE);
    const Tick darkness=atoi(dark)*f/1000;
    Tick front=0;
    const Tick start=now();
    bool interrupted=false, minimized=false;
    for(int slot=0;slot<hz*seconds;++slot) {
        // A synthetic presentation outage without destroying the selected window.
        if (interruption && !interrupted && slot>=hz*5) { interrupted=true; Sleep(2400); }
        if (interruption && !minimized && slot>=hz*12) {
            minimized=true;
            ShowWindow(window,SW_SHOWMINNOACTIVE);
            const Tick resume=now()+f*26/10;
            while(now()<resume) {
                MSG message{};
                while(PeekMessageW(&message,nullptr,0,0,PM_REMOVE)) DispatchMessageW(&message);
                Sleep(10);
            }
            ShowWindow(window,SW_RESTORE);
            if (IsIconic(window)) return 6;
        }
        MSG msg{};
        while(PeekMessageW(&msg,nullptr,0,0,PM_REMOVE)) DispatchMessageW(&msg);
        if(!IsWindow(window)) break;
        const Tick target=start+slot*f/hz;
        Tick t=now();
        if(t<target) {
            LARGE_INTEGER due; due.QuadPart=-std::max<Tick>(1,(target-t)*10000000/f);
            if(!SetWaitableTimer(timer,&due,0,nullptr,nullptr,FALSE) ||
                WaitForSingleObject(timer,500)!=WAIT_OBJECT_0) break;
            t=now();
        }
        slot=std::max(slot,static_cast<int>(((t-start+1)*hz-1)/f));
        if(slot>=hz*seconds) break;
        const float bg[]={0.05f,0.10f,0.16f,1}, white[]={1,1,1,1}, black[]={0,0,0,1};
        const float amber[]={1,0.55f,0.14f,1};
        ctx->ClearRenderTargetView(view.Get(),bg);
        const int x=slot*11%(w-48);
        D3D11_RECT bar{x,0,x+48,h}; ctx->ClearView(view.Get(),amber,&bar,1);
        if (argc >= 5) {
            const float swatches[][4] = {{1,0,0,1}, {0,1,0,1}, {0,0,1,1},
                {0.05f,0.05f,0.05f,1}, {0.5f,0.5f,0.5f,1}, {0.95f,0.95f,0.95f,1}};
            for (int i=0; i<6; ++i) {
                D3D11_RECT patch{i*w/6,h/5,(i+1)*w/6,h*3/10};
                ctx->ClearView(view.Get(),swatches[i],&patch,1);
            }
            if (geometry) {
                // Keep the moving bar away from the measured red boundary.
                D3D11_RECT surround{0,0,112,112};
                ctx->ClearView(view.Get(),bg,&surround,1);
                D3D11_RECT corners[] = {{0,0,64,64}, {w-64,0,w,64},
                    {0,h-64,64,h}, {w-64,h-64,w,h}};
                for (int i=0; i<4; ++i)
                    ctx->ClearView(view.Get(),i==3 ? white : swatches[i],&corners[i],1);
            }
        }
        unsigned bits=unsigned(slot)|((std::popcount(unsigned(slot))%2)<<16)|((slot%hz==0)<<17)|(1<<18);
        for(int i=0;i<20;++i) {
            D3D11_RECT rect{i*w/20,h*2/5,(i+1)*w/20,h*3/5};
            ctx->ClearView(view.Get(),(bits>>i)&1?white:black,&rect,1);
        }
        if (geometry) {
            // Between the two middle ID samples. Keep the reticle symmetric
            // about the source centre, including a centre pixel for odd width.
            D3D11_RECT field{w/2-42,h/2-42,(w+1)/2+42,h/2+42};
            D3D11_RECT cross[] = {{w/2-3,h/2-24,(w+1)/2+3,h/2+24},
                                  {w/2-24,h/2-3,(w+1)/2+24,h/2+3}};
            ctx->ClearView(view.Get(),black,&field,1);
            ctx->ClearView(view.Get(),white,cross,2);
        }
        if (GetForegroundWindow()!=window) front=0;
        else if (!front) front=now();
        if (darkness && (!front || now()-front<darkness)) ctx->ClearRenderTargetView(view.Get(),black);
        Tick before=now(); HRESULT hr=swap->Present(0,0);
        trace.push_back({slot,start+slot*f/hz,before,now(),hr});
        if(FAILED(hr)) break;
    }
    const bool complete=!trace.empty() && (trace.back().slot==hz*seconds-1 || now()-start>=seconds*f);
    printf("expected=%d attempts=%zu\n",hz*seconds,trace.size());
    CloseHandle(timer);
    if(IsWindow(window)) DestroyWindow(window);
    for(const auto& r:trace) fprintf(file,"%d,%lld,%lld,%lld,%ld,%lld,%d\n",
        r.slot,r.deadline,r.before,r.after,r.hr,f,hz);
    if(fclose(file) || !complete || FAILED(trace.back().hr)) return 5;
    return 0;
}
