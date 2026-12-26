// Records how bright an HDR game is, as a small grey video on stdout. The clip
// keeps the colours and the detail; this keeps what its ordinary range cannot.
// A program of its own, so the recorder never waits for it.
//
// light WINDOW MODE,ZOOM,X,Y [upright]   raw NV12 frames, 60 a second, of
// 960 x 540, or 540 x 960 for an upright recording
#define NOMINMAX
#include <windows.h>
#include <d3d11_4.h>
#include <fcntl.h>
#include <io.h>
#include <winrt/Windows.Foundation.h>
#include <winrt/Windows.Graphics.Capture.h>
#include <winrt/Windows.Graphics.DirectX.Direct3D11.h>
#include <windows.graphics.capture.interop.h>
#include <windows.graphics.directx.direct3d11.interop.h>
#include <cstdio>
#include "framing.h"
#include "tone.h"
namespace cap=winrt::Windows::Graphics::Capture;
namespace dx=winrt::Windows::Graphics::DirectX;
using winrt::check_hresult;
using winrt::com_ptr;

constexpr int RATE=60;
static const char kShader[]=R"(
Texture2D<float4> Frame : register(t0);
RWTexture2D<unorm float> Out : register(u0);
cbuffer Args : register(b0) { float4 From, To; float White; float3 none; };
[numthreads(8,8,1)] void main(uint3 id : SV_DispatchThreadID) {
    // Where this point of the finished 1080p picture comes from.
    float most = 0;
    [unroll] for (int i = 0; i < 16; i++) {
        float2 p = (id.xy+(float2(i%4, i/4)+.5)/4)*2;
        if (any(p < To.xy) || any(p >= To.zw)) continue;
        float2 at = From.xy+(p-To.xy)*(From.zw-From.xy)/(To.zw-To.xy);
        float3 c = Frame.Load(int3(at, 0)).rgb;
        // The clip has the exact edges, so here a light may be a little large.
        most = max(most, max(c.r, max(c.g, c.b)));
    }
    // Five doublings from just below white, in the range of ordinary video.
    float v = saturate((log2(max(most/White, .01))+.25)/5);
    Out[id.xy] = (16+219*v)/255;
}
)";
static LONGLONG now() { LARGE_INTEGER t; QueryPerformanceCounter(&t); return t.QuadPart; }

int wmain(int argc, wchar_t** argv) try {
    int mode{}, zoom{}, x{}, y{};
    if ((argc!=3 && argc!=4) || swscanf_s(argv[2],L"%d,%d,%d,%d",&mode,&zoom,&x,&y)!=4) return 1;
    const Canvas canvas=argc==4 ? Canvas{1080,1920} : Canvas{};
    const UINT W=canvas.w/2, H=canvas.h/2;
    const auto window=reinterpret_cast<HWND>(_wcstoui64(argv[1],nullptr,10));
    SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    SetPriorityClass(GetCurrentProcess(),BELOW_NORMAL_PRIORITY_CLASS);
    _setmode(_fileno(stdout),_O_BINARY);
    winrt::init_apartment(winrt::apartment_type::multi_threaded);
    const auto screen=[&] { return hdrScreen(MonitorFromWindow(window,MONITOR_DEFAULTTONEAREST)); };
    const auto shown=screen();
    if (!shown || !IsWindow(window)) return 5;  // Nothing to keep here.
    com_ptr<ID3D11Device> device;
    com_ptr<ID3D11DeviceContext> context;
    check_hresult(D3D11CreateDevice(nullptr,D3D_DRIVER_TYPE_HARDWARE,nullptr,D3D11_CREATE_DEVICE_BGRA_SUPPORT,nullptr,0,
                                    D3D11_SDK_VERSION,device.put(),nullptr,context.put()));
    // The game comes first.
    if (const auto dxgi=device.try_as<IDXGIDevice>()) dxgi->SetGPUThreadPriority(-3);
    com_ptr<::IInspectable> inspectable;
    check_hresult(CreateDirect3D11DeviceFromDXGIDevice(device.as<IDXGIDevice>().get(),inspectable.put()));
    const auto direct=inspectable.as<dx::Direct3D11::IDirect3DDevice>();
    cap::GraphicsCaptureItem item{nullptr};
    check_hresult(winrt::get_activation_factory<cap::GraphicsCaptureItem,IGraphicsCaptureItemInterop>()->CreateForWindow(
        window,winrt::guid_of<cap::GraphicsCaptureItem>(),winrt::put_abi(item)));
    const auto size=item.Size();
    if (size.Width<320 || size.Height<180) return 5;
    const auto pool=cap::Direct3D11CaptureFramePool::CreateFreeThreaded(direct,dx::DirectXPixelFormat::R16G16B16A16Float,2,size);
    const auto session=pool.CreateCaptureSession(item);
    session.IsCursorCaptureEnabled(false);
    try { if (const auto s=session.try_as<cap::IGraphicsCaptureSession3>()) s.IsBorderRequired(false); } catch (...) {}
    try { if (const auto s=session.try_as<cap::IGraphicsCaptureSession5>()) s.MinUpdateInterval(winrt::Windows::Foundation::TimeSpan{100000}); } catch (...) {}
    com_ptr<ID3DBlob> code, errors;
    check_hresult(D3DCompile(kShader,sizeof(kShader)-1,"light",nullptr,nullptr,"main","cs_5_0",D3DCOMPILE_OPTIMIZATION_LEVEL3,0,code.put(),errors.put()));
    com_ptr<ID3D11ComputeShader> shader;
    check_hresult(device->CreateComputeShader(code->GetBufferPointer(),code->GetBufferSize(),nullptr,shader.put()));
    const Framing f(size.Width,size.Height,mode,zoom,x,y,canvas);
    const float args[12]={float(f.source.left),float(f.source.top),float(f.source.right),float(f.source.bottom),
                          float(f.target.left),float(f.target.top),float(f.target.right),float(f.target.bottom),shown->white};
    com_ptr<ID3D11Buffer> constants;
    D3D11_BUFFER_DESC b{sizeof(args),D3D11_USAGE_IMMUTABLE,D3D11_BIND_CONSTANT_BUFFER};
    D3D11_SUBRESOURCE_DATA data{args,0,0};
    check_hresult(device->CreateBuffer(&b,&data,constants.put()));
    com_ptr<ID3D11Texture2D> grey, ring[3];
    com_ptr<ID3D11UnorderedAccessView> write;
    D3D11_TEXTURE2D_DESC d{W,H,1,1,DXGI_FORMAT_R8_UNORM,{1,0},D3D11_USAGE_DEFAULT,D3D11_BIND_UNORDERED_ACCESS};
    check_hresult(device->CreateTexture2D(&d,nullptr,grey.put()));
    check_hresult(device->CreateUnorderedAccessView(grey.get(),nullptr,write.put()));
    const float nothing[4]{16/255.f};
    context->ClearUnorderedAccessViewFloat(write.get(),nothing);
    d.Usage=D3D11_USAGE_STAGING; d.BindFlags=0; d.CPUAccessFlags=D3D11_CPU_ACCESS_READ;
    for (auto& r : ring) check_hresult(device->CreateTexture2D(&d,nullptr,r.put()));
    session.StartCapture();
    LARGE_INTEGER freq;
    QueryPerformanceFrequency(&freq);
    const winrt::handle timer{CreateWaitableTimerExW(nullptr,nullptr,CREATE_WAITABLE_TIMER_HIGH_RESOLUTION,TIMER_ALL_ACCESS)};
    if (!timer) return 2;
    const LONGLONG start=now()+freq.QuadPart/5;
    // Picture number n is what the screen showed at this time plus n/60 s.
    fprintf(stderr,"start %lld white %.4f\n",start,shown->white*80);
    fflush(stderr);
    // With empty colours, as NV12. FFmpeg would change the range of plain grey.
    std::vector<BYTE> out(size_t(W)*H*3/2,128);
    for (LONGLONG n=0;;++n) {
        const LONGLONG due=start+n*freq.QuadPart/RATE, left=due-now();
        if (left>0) {
            LARGE_INTEGER wait;
            wait.QuadPart=-(left*10000000/freq.QuadPart);
            SetWaitableTimer(timer.get(),&wait,0,nullptr,nullptr,FALSE);
            WaitForSingleObject(timer.get(),INFINITE);
        }
        if (n%RATE==0) {
            const auto still=screen();
            if (!IsWindow(window) || !still || still->white!=shown->white) return 5;
        }
        // The newest picture. While there is none, the last one stays.
        cap::Direct3D11CaptureFrame frame{nullptr};
        while (const auto next=pool.TryGetNextFrame()) {
            if (frame) frame.Close();
            frame=next;
        }
        if (frame) {
            if (frame.ContentSize()!=size) return 5;
            com_ptr<ID3D11Texture2D> surface;
            check_hresult(frame.Surface().as<::Windows::Graphics::DirectX::Direct3D11::IDirect3DDxgiInterfaceAccess>()->GetInterface(
                __uuidof(ID3D11Texture2D),surface.put_void()));
            com_ptr<ID3D11ShaderResourceView> view;
            check_hresult(device->CreateShaderResourceView(surface.get(),nullptr,view.put()));
            ID3D11ShaderResourceView *in=view.get(), *none{};
            ID3D11UnorderedAccessView *to=write.get(), *off{};
            ID3D11Buffer* c=constants.get();
            context->CSSetShader(shader.get(),nullptr,0);
            context->CSSetConstantBuffers(0,1,&c);
            context->CSSetShaderResources(0,1,&in);
            context->CSSetUnorderedAccessViews(0,1,&to,nullptr);
            context->Dispatch((W+7)/8,(H+7)/8,1);
            context->CSSetUnorderedAccessViews(0,1,&off,nullptr);
            context->CSSetShaderResources(0,1,&none);
            frame.Close();
        }
        context->CopyResource(ring[n%3].get(),grey.get());
        context->Flush();
        if (n<2) continue;
        // The one from two pictures ago, which the card has finished.
        const auto& ready=ring[(n-2)%3];
        D3D11_MAPPED_SUBRESOURCE m{};
        check_hresult(context->Map(ready.get(),0,D3D11_MAP_READ,0,&m));
        for (UINT row=0;row<H;++row) memcpy(out.data()+size_t(row)*W,static_cast<BYTE*>(m.pData)+size_t(row)*m.RowPitch,W);
        context->Unmap(ready.get(),0);
        if (fwrite(out.data(),1,out.size(),stdout)!=out.size()) return 0;  // Nobody reads any more.
    }
} catch (const winrt::hresult_error& e) { fprintf(stderr,"failed 0x%08x\n",unsigned(e.code())); return 3; }
catch (const std::exception& e) { fprintf(stderr,"failed %s\n",e.what()); return 3; }
