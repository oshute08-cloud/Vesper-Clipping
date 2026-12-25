// Draws the Live scene and writes 1080p60 NV12 to stdout. It borrows game
// frames like the preview does, so a slow stream can only skip its own frames.
// The picture is replaced by a card whenever the game is not on screen.
//   stream.exe PREFIX SCENE    "source PID" on stdin names the capture process.
#define UNICODE
#include "../ui/src/camera.cpp"
#include "framing.h"
#include "preview_link.h"
#include <avrt.h>
#include <d2d1_3.h>
#include <d3d11_4.h>
#include <dwrite.h>
#include <dxgi1_3.h>
#include <wincodec.h>
#include <algorithm>
#include <atomic>
#include <condition_variable>
#include <deque>
#include <mutex>
#include <thread>
#include <vector>
#include <cstdio>
#include <filesystem>
#include <fstream>

namespace {
constexpr UINT W=1920,H=1080,FPS=60;
constexpr UINT SW=480,SH=270;
LONG64 now() { LARGE_INTEGER t; QueryPerformanceCounter(&t); return t.QuadPart; }

struct SceneFile {
    int mode=1;
    bool game=true, hide=false, mirror=false;
    float x=.96f,y=.94f,size=30;
    std::wstring device,image;
    bool operator==(const SceneFile&) const=default;
};
std::wstring wide(const std::string& s) {
    std::wstring out(s.size()+1,L'\0');
    const int n=MultiByteToWideChar(CP_UTF8,0,s.data(),int(s.size()),out.data(),int(out.size()));
    out.resize(n);
    return out;
}
bool readScene(const wchar_t* path,SceneFile& scene) {
    std::ifstream in{std::filesystem::path(path)};
    if (!in) return false;
    SceneFile made;
    std::string line;
    while (std::getline(in,line)) {
        if (!line.empty() && line.back()=='\r') line.pop_back();
        const auto gap=line.find(' ');
        const auto key=line.substr(0,gap), value=gap==std::string::npos?"":line.substr(gap+1);
        int a{},b{}; float x{},y{},z{};
        if (key=="mode" && sscanf_s(value.c_str(),"%d",&a)==1 && a>=0 && a<=2) made.mode=a;
        if (key=="game") made.game=value=="1";
        if (key=="hide") made.hide=value=="1";
        if (key=="camera" && sscanf_s(value.c_str(),"%f %f %f %d",&x,&y,&z,&b)==4) {
            made.x=std::clamp(x,0.f,1.f); made.y=std::clamp(y,0.f,1.f);
            made.size=std::clamp(z,15.f,100.f); made.mirror=b!=0;
        }
        if (key=="device") made.device=wide(value);
        if (key=="image") made.image=wide(value);
    }
    scene=made;
    return true;
}

// The game texture shared by the capture process.
struct Link {
    std::wstring prefix;
    DWORD pid{};
    std::unique_ptr<PreviewMap> map;
    ComPtr<ID3D11Texture2D> image;
    ComPtr<IDXGIKeyedMutex> mutex;
    HANDLE shared{};
    LONG64 token{};
    LONG w{},h{};
    ULONGLONG retry{},last{};
    bool desktop{};
    void close() {
        if (map && map->link && token) InterlockedCompareExchange64(&map->link->token,0,token);
        mutex.Reset(); image.Reset();
        if (shared) CloseHandle(shared);
        shared=nullptr; token=0; map.reset();
    }
    ~Link() { close(); }
    bool open(ID3D11Device* device) {
        map=std::make_unique<PreviewMap>();
        if (!map->connect(prefix+L"-"+std::to_wstring(pid),false)) return false;
        w=map->link->width; h=map->link->height; desktop=map->link->desktop!=0;
        if (w<1 || h<1 || w>16384 || h>16384) return false;
        D3D11_TEXTURE2D_DESC d{};
        d.Width=w; d.Height=h; d.Format=DXGI_FORMAT_B8G8R8A8_UNORM;
        d.ArraySize=d.MipLevels=d.SampleDesc.Count=1;
        d.BindFlags=D3D11_BIND_SHADER_RESOURCE|D3D11_BIND_RENDER_TARGET;
        d.MiscFlags=D3D11_RESOURCE_MISC_SHARED_NTHANDLE|D3D11_RESOURCE_MISC_SHARED_KEYEDMUTEX;
        ComPtr<IDXGIResource1> resource;
        token=now();
        if (FAILED(device->CreateTexture2D(&d,nullptr,&image)) || FAILED(image.As(&mutex)) ||
            FAILED(image.As(&resource)) || FAILED(resource->CreateSharedHandle(nullptr,
                DXGI_SHARED_RESOURCE_READ|DXGI_SHARED_RESOURCE_WRITE,map->texture(token).c_str(),&shared))) {
            token=0;
            return false;
        }
        InterlockedExchange(&map->link->rate,FPS);
        InterlockedExchange64(&map->link->heartbeat,GetTickCount64());
        InterlockedExchange64(&map->link->token,token);
        last=GetTickCount64();
        return true;
    }
    // Copies a new frame. True while the last one may still be shown.
    bool update(ID3D11Device* device,ID3D11DeviceContext* ctx,ComPtr<ID3D11Texture2D>& game,bool& changed) {
        const auto tick=GetTickCount64();
        if (!pid) return false;
        if (map && (map->link->width!=w || map->link->height!=h || (map->link->desktop!=0)!=desktop)) close();
        if (!map) {
            if (tick<retry) return false;
            retry=tick+200;
            if (!open(device)) { close(); return false; }
        }
        InterlockedExchange64(&map->link->heartbeat,tick);
        // Never show the desktop, even for the frame before the switch.
        if (desktop) return false;
        const HRESULT hr=mutex->AcquireSync(1,0);
        if (hr==S_OK) {
            D3D11_TEXTURE2D_DESC d{};
            if (game) game->GetDesc(&d);
            if (!game || d.Width!=UINT(w) || d.Height!=UINT(h)) {
                image->GetDesc(&d);
                d.MiscFlags=0;
                d.BindFlags=D3D11_BIND_SHADER_RESOURCE;
                game.Reset();
                check(device->CreateTexture2D(&d,nullptr,&game));
                changed=true;
            }
            ctx->CopyResource(game.Get(),image.Get());
            mutex->ReleaseSync(0);
            last=tick;
            return true;
        }
        if (hr!=WAIT_TIMEOUT) { close(); return false; }
        // A still picture sends nothing. A capture process that is gone does not
        // clear its token, so its own process handle decides.
        return game && !changed;
    }
};

struct Studio {
    ComPtr<ID3D11Device> device;
    ComPtr<ID3D11DeviceContext> ctx;
    ComPtr<ID2D1Factory1> factory;
    ComPtr<ID2D1DeviceContext> d2d;
    ComPtr<ID2D1Bitmap1> canvas,tiny,game,still;
    ComPtr<ID3D11Texture2D> canvasTexture,smallTexture,smallCopy,gameTexture,nv12;
    ComPtr<ID2D1Bitmap> video;
    ComPtr<ID2D1SolidColorBrush> brush;
    ComPtr<IDWriteTextFormat> big;
    ComPtr<ID3D11VideoDevice> vd;
    ComPtr<ID3D11VideoContext1> vc;
    ComPtr<ID3D11VideoProcessorEnumerator> kinds;
    ComPtr<ID3D11VideoProcessor> processor;
    ComPtr<ID3D11VideoProcessorInputView> in;
    ComPtr<ID3D11VideoProcessorOutputView> out;
    ComPtr<ID3D11Texture2D> ring[3];
    SceneFile scene;
    std::wstring loaded;
    void* camera{};
    std::wstring cameraId;
    std::vector<BYTE> pixels=std::vector<BYTE>(1280*720*4);
    UINT cw{},ch{};
    ULONGLONG seen{},again{};
    ~Studio() { if (camera) vesper_camera_stop(camera); }
    ComPtr<ID3D11Texture2D> texture(UINT w,UINT h,DXGI_FORMAT f,UINT bind,D3D11_USAGE usage=D3D11_USAGE_DEFAULT) {
        D3D11_TEXTURE2D_DESC d{};
        d.Width=w; d.Height=h; d.Format=f; d.Usage=usage;
        d.ArraySize=d.MipLevels=d.SampleDesc.Count=1;
        d.BindFlags=bind;
        if (usage==D3D11_USAGE_STAGING) d.CPUAccessFlags=D3D11_CPU_ACCESS_READ;
        ComPtr<ID3D11Texture2D> t;
        check(device->CreateTexture2D(&d,nullptr,&t));
        return t;
    }
    ComPtr<ID2D1Bitmap1> bitmap(ID3D11Texture2D* t,bool target) {
        ComPtr<IDXGISurface> surface;
        check(t->QueryInterface(IID_PPV_ARGS(&surface)));
        auto p=D2D1::BitmapProperties1(target?D2D1_BITMAP_OPTIONS_TARGET|D2D1_BITMAP_OPTIONS_CANNOT_DRAW:D2D1_BITMAP_OPTIONS_NONE,
            D2D1::PixelFormat(DXGI_FORMAT_B8G8R8A8_UNORM,D2D1_ALPHA_MODE_IGNORE));
        ComPtr<ID2D1Bitmap1> b;
        check(d2d->CreateBitmapFromDxgiSurface(surface.Get(),p,&b));
        return b;
    }
    void init() {
        check(D3D11CreateDevice(nullptr,D3D_DRIVER_TYPE_HARDWARE,nullptr,
            D3D11_CREATE_DEVICE_BGRA_SUPPORT|D3D11_CREATE_DEVICE_VIDEO_SUPPORT,nullptr,0,D3D11_SDK_VERSION,&device,nullptr,&ctx));
        ComPtr<IDXGIDevice> dx;
        check(device.As(&dx));
        dx->SetGPUThreadPriority(-1);
        check(D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED,IID_PPV_ARGS(factory.GetAddressOf())));
        ComPtr<ID2D1Device> dev;
        check(factory->CreateDevice(dx.Get(),&dev));
        check(dev->CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE,&d2d));
        canvasTexture=texture(W,H,DXGI_FORMAT_B8G8R8A8_UNORM,D3D11_BIND_RENDER_TARGET|D3D11_BIND_SHADER_RESOURCE);
        canvas=bitmap(canvasTexture.Get(),true);
        smallTexture=texture(SW,SH,DXGI_FORMAT_B8G8R8A8_UNORM,D3D11_BIND_RENDER_TARGET|D3D11_BIND_SHADER_RESOURCE);
        tiny=bitmap(smallTexture.Get(),true);
        smallCopy=texture(SW,SH,DXGI_FORMAT_B8G8R8A8_UNORM,0,D3D11_USAGE_STAGING);
        nv12=texture(W,H,DXGI_FORMAT_NV12,D3D11_BIND_RENDER_TARGET);
        for (auto& t:ring) t=texture(W,H,DXGI_FORMAT_NV12,0,D3D11_USAGE_STAGING);
        check(d2d->CreateSolidColorBrush(D2D1::ColorF(1,1,1,.86f),&brush));
        ComPtr<IDWriteFactory> write;
        check(DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED,__uuidof(IDWriteFactory),&write));
        check(write->CreateTextFormat(L"Segoe UI",nullptr,DWRITE_FONT_WEIGHT_SEMI_LIGHT,DWRITE_FONT_STYLE_NORMAL,
            DWRITE_FONT_STRETCH_NORMAL,72,L"",&big));
        big->SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER);
        big->SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
        // Full-range RGB to limited BT.709.
        check(device.As(&vd));
        ComPtr<ID3D11VideoContext> plain;
        check(ctx.As(&plain));
        check(plain.As(&vc));
        D3D11_VIDEO_PROCESSOR_CONTENT_DESC c{D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,{FPS,1},W,H,{FPS,1},W,H,
            D3D11_VIDEO_USAGE_PLAYBACK_NORMAL};
        check(vd->CreateVideoProcessorEnumerator(&c,&kinds));
        check(vd->CreateVideoProcessor(kinds.Get(),0,&processor));
        D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC i{};
        i.ViewDimension=D3D11_VPIV_DIMENSION_TEXTURE2D;
        check(vd->CreateVideoProcessorInputView(canvasTexture.Get(),kinds.Get(),&i,&in));
        D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC o{D3D11_VPOV_DIMENSION_TEXTURE2D};
        check(vd->CreateVideoProcessorOutputView(nv12.Get(),kinds.Get(),&o,&out));
        vc->VideoProcessorSetStreamAutoProcessingMode(processor.Get(),0,FALSE);
        vc->VideoProcessorSetStreamColorSpace1(processor.Get(),0,DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709);
        vc->VideoProcessorSetOutputColorSpace1(processor.Get(),DXGI_COLOR_SPACE_YCBCR_STUDIO_G22_LEFT_P709);
    }
    void picture(const std::wstring& path) {
        if (path==loaded) return;
        loaded=path;
        still.Reset();
        if (path.empty()) return;
        try {
            ComPtr<IWICImagingFactory> wic;
            check(CoCreateInstance(CLSID_WICImagingFactory,nullptr,CLSCTX_INPROC_SERVER,IID_PPV_ARGS(&wic)));
            ComPtr<IWICBitmapDecoder> decoder;
            check(wic->CreateDecoderFromFilename(path.c_str(),nullptr,GENERIC_READ,WICDecodeMetadataCacheOnDemand,&decoder));
            ComPtr<IWICBitmapFrameDecode> frame;
            check(decoder->GetFrame(0,&frame));
            UINT w{},h{};
            check(frame->GetSize(&w,&h));
            if (!w || !h || w>8192 || h>8192) return;
            ComPtr<IWICFormatConverter> pixel;
            check(wic->CreateFormatConverter(&pixel));
            check(pixel->Initialize(frame.Get(),GUID_WICPixelFormat32bppPBGRA,WICBitmapDitherTypeNone,nullptr,0,WICBitmapPaletteTypeCustom));
            check(d2d->CreateBitmapFromWicBitmap(pixel.Get(),nullptr,&still));
        } catch (HRESULT) { fputs("image missing\n",stderr); }
    }
    // Starts, follows and restarts the camera. A lost one only leaves the scene.
    void film() {
        const auto tick=GetTickCount64();
        const auto drop=[&] {
            if (camera) vesper_camera_stop(camera);
            camera=nullptr;
            video.Reset();
        };
        if (scene.device!=cameraId) {
            drop();
            cameraId=scene.device;
            again=0;
        }
        if (cameraId.empty()) return;
        if (!camera && tick>=again) {
            camera=vesper_camera_start(cameraId.c_str());
            seen=tick;
        }
        if (!camera) return;
        UINT w{},h{};
        const int got=vesper_camera_frame(camera,pixels.data(),UINT(pixels.size()),&w,&h,30);
        if (got<0 || tick-seen>(video?3000u:8000u)) {
            fputs("camera lost\n",stderr);
            drop();
            again=tick+3000;
            return;
        }
        if (!got) return;
        if (!video || w!=cw || h!=ch) {
            fputs("camera on\n",stderr);
            video.Reset();
            check(d2d->CreateBitmap(D2D1::SizeU(w,h),nullptr,0,
                D2D1::BitmapProperties(D2D1::PixelFormat(DXGI_FORMAT_R8G8B8A8_UNORM,D2D1_ALPHA_MODE_IGNORE)),&video));
            cw=w; ch=h;
        }
        seen=tick;
        check(video->CopyFromMemory(nullptr,pixels.data(),w*4));
    }
    void draw(bool visible) {
        const auto all=D2D1::RectF(0,0,float(W),float(H));
        const auto smooth=D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC;
        const bool card=scene.hide || (scene.game && !visible);
        d2d->SetTarget(canvas.Get());
        d2d->BeginDraw();
        d2d->Clear(card?D2D1::ColorF(.055f,.055f,.063f):D2D1::ColorF(0,0,0));
        if (card) {
            // Also keeps the camera off, so stepping away is always private.
            const wchar_t text[]=L"Be right back";
            d2d->DrawText(text,ARRAYSIZE(text)-1,big.Get(),all,brush.Get());
        } else if (scene.game) {
            D3D11_TEXTURE2D_DESC d{};
            gameTexture->GetDesc(&d);
            const Framing f(d.Width,d.Height,scene.mode);
            const auto rect=[](RECT r){ return D2D1::RectF(float(r.left),float(r.top),float(r.right),float(r.bottom)); };
            const bool same=f.identity && d.Width==W && d.Height==H;
            const auto to=rect(f.target),from=rect(f.source);
            d2d->DrawBitmap(game.Get(),&to,1,same?D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR:smooth,&from);
        } else if (still) {
            const auto s=still->GetSize();
            const float scale=std::max(W/s.width,H/s.height);
            const float w=s.width*scale,h=s.height*scale;
            const auto to=D2D1::RectF((W-w)/2,(H-h)/2,(W+w)/2,(H+h)/2);
            d2d->DrawBitmap(still.Get(),&to,1,smooth);
        }
        if (!card && video) {
            const float scale=std::min(W/float(cw),H/float(ch))*scene.size/100;
            const float w=cw*scale,h=ch*scale;
            const float x=(W-w)*scene.x,y=(H-h)*scene.y;
            const auto to=D2D1::RectF(x,y,x+w,y+h);
            if (scene.mirror) d2d->SetTransform(D2D1::Matrix3x2F::Scale(-1,1,D2D1::Point2F(x+w/2,y+h/2)));
            d2d->DrawBitmap(video.Get(),&to,1,smooth);
            d2d->SetTransform(D2D1::Matrix3x2F::Identity());
        }
        check(d2d->EndDraw());
        D3D11_VIDEO_PROCESSOR_STREAM s{};
        s.Enable=TRUE;
        s.pInputSurface=in.Get();
        check(vc->VideoProcessorBlt(processor.Get(),out.Get(),0,1,&s));
    }
};

// What viewers see, at a tenth of a second, for the app's monitor.
struct Monitor {
    HANDLE file{};
    BYTE* data{};
    bool open(const std::wstring& name) {
        file=CreateFileMappingW(INVALID_HANDLE_VALUE,nullptr,PAGE_READWRITE,0,16+SW*SH*4,name.c_str());
        if (file) data=static_cast<BYTE*>(MapViewOfFile(file,FILE_MAP_WRITE,0,0,0));
        return data!=nullptr;
    }
    ~Monitor() { if (data) UnmapViewOfFile(data); if (file) CloseHandle(file); }
    void publish(Studio& s) {
        s.ctx->CopyResource(s.smallCopy.Get(),s.smallTexture.Get());
        D3D11_MAPPED_SUBRESOURCE m{};
        if (FAILED(s.ctx->Map(s.smallCopy.Get(),0,D3D11_MAP_READ,0,&m))) return;
        // Odd while writing. A reader tries again when it changed meanwhile.
        const auto count=reinterpret_cast<volatile LONG64*>(data);
        InterlockedIncrement64(count);
        for (UINT y=0;y<SH;++y) memcpy(data+16+y*SW*4,static_cast<BYTE*>(m.pData)+y*m.RowPitch,SW*4);
        InterlockedIncrement64(count);
        s.ctx->Unmap(s.smallCopy.Get(),0);
    }
};
}

// Pictures on their way to FFmpeg. It reads them in bursts, in step with the
// sound, so a few can wait here. Nothing is drawn late because of a pause.
class Outlet {
    static constexpr size_t MOST=12;
    const HANDLE pipe;
    std::mutex lock;
    std::condition_variable changed;
    std::deque<std::vector<BYTE>> full, spare;
    size_t made=0;
    bool broken=false;
    std::atomic<bool> ended{false};
    std::thread writer;
    void run() {
        for (std::vector<BYTE> next;;) {
            {
                std::unique_lock held(lock);
                if (!next.empty()) spare.push_back(std::move(next));
                changed.notify_all();
                changed.wait(held,[&]{ return ended || !full.empty(); });
                if (full.empty()) return;
                next=std::move(full.front());
                full.pop_front();
            }
            for (size_t at=0;at<next.size();) {
                DWORD n{};
                if (ended || !WriteFile(pipe,next.data()+at,DWORD(std::min<size_t>(1<<20,next.size()-at)),&n,nullptr)) {
                    std::lock_guard held(lock);
                    broken=true;
                    changed.notify_all();
                    return;
                }
                at+=n;
            }
        }
    }
public:
    explicit Outlet(HANDLE to) : pipe(to), writer(&Outlet::run,this) {}
    ~Outlet() {
        // What waits belongs to a stream that has been stopped.
        { std::lock_guard held(lock); ended=true; full.clear(); }
        changed.notify_all();
        // It can be about to write when the first of these comes.
        while (WaitForSingleObject(writer.native_handle(),20)==WAIT_TIMEOUT) CancelSynchronousIo(writer.native_handle());
        writer.join();
    }
    // Waits while no room is left. False once nobody reads any more.
    bool give(const std::vector<BYTE>& frame) {
        std::unique_lock held(lock);
        changed.wait(held,[&]{ return broken || !spare.empty() || made<MOST; });
        if (broken) return false;
        std::vector<BYTE> room;
        if (spare.empty()) ++made;
        else { room=std::move(spare.front()); spare.pop_front(); }
        room.assign(frame.begin(),frame.end());
        full.push_back(std::move(room));
        changed.notify_all();
        return true;
    }
};

int wmain(int argc,wchar_t** argv) try {
    if (argc!=3) return 1;
    Runtime runtime;
    check(runtime.mf);
    setvbuf(stderr,nullptr,_IONBF,0);
    SetPriorityClass(GetCurrentProcess(),BELOW_NORMAL_PRIORITY_CLASS);
    Studio studio;
    studio.init();
    Link link;
    link.prefix=argv[1];
    Monitor monitor;
    monitor.open(std::wstring(argv[1])+L"-program");
    // Commands arrive on their own thread. The end of stdin ends the stream.
    std::atomic<DWORD> source{};
    std::atomic<bool> stop{};
    std::thread([&] {
        char line[64];
        while (fgets(line,sizeof(line),stdin)) {
            unsigned long pid{};
            if (sscanf_s(line,"source %lu",&pid)==1) source=pid;
        }
        stop=true;
    }).detach();
    const auto pipe=GetStdHandle(STD_OUTPUT_HANDLE);
    LARGE_INTEGER freq;
    QueryPerformanceFrequency(&freq);
    const auto f=freq.QuadPart;
    const HANDLE timer=CreateWaitableTimerExW(nullptr,nullptr,CREATE_WAITABLE_TIMER_HIGH_RESOLUTION,TIMER_ALL_ACCESS);
    if (!timer) return 2;
    std::vector<BYTE> frame(W*H*3/2);
    ULONGLONG nextScene=0,nextStats=GetTickCount64()+1000;
    UINT64 repeated=0;
    int shown=-1;
    const LONG64 start=now()+f/10;
    fprintf(stderr,"start %lld\n",start);
    Outlet outlet(pipe);
    const auto write=[&]() { return outlet.give(frame); };
    UINT64 drawn=0;
    for (UINT64 n=0;!stop;++n) {
        const LONG64 due=start+LONG64(n)*f/FPS;
        LONG64 t=now();
        if (t<due) {
            LARGE_INTEGER wait;
            wait.QuadPart=-((due-t)*10000000/f);
            SetWaitableTimer(timer,&wait,0,nullptr,nullptr,FALSE);
            WaitForSingleObject(timer,INFINITE);
        } else if (t-due>f/20 && drawn>=3) {
            // Behind. Repeat a picture so that sound and video stay together.
            ++repeated;
            if (!write()) break;
            continue;
        }
        const auto tick=GetTickCount64();
        if (tick>=nextScene) {
            nextScene=tick+100;
            readScene(argv[2],studio.scene);
            studio.picture(studio.scene.game?L"":studio.scene.image);
        }
        if (const auto pid=source.load();pid!=link.pid) {
            link.close();
            link.pid=pid;
        }
        bool changed=false;
        const bool visible=studio.scene.game && link.update(studio.device.Get(),studio.ctx.Get(),studio.gameTexture,changed);
        if (changed) {
            studio.game.Reset();
            studio.game=studio.bitmap(studio.gameTexture.Get(),false);
        }
        if (!studio.scene.game) link.close();
        studio.film();
        const bool usable=visible && studio.game;
        studio.draw(usable);
        const int view=studio.scene.hide?0:!studio.scene.game?1:usable?2:3;
        if (view!=shown) {
            constexpr const char* names[]={"hidden","image","game","waiting"};
            fprintf(stderr,"view %s\n",names[view]);
            shown=view;
        }
        studio.ctx->CopyResource(studio.ring[drawn%3].Get(),studio.nv12.Get());
        if (monitor.data && n%6==0) {
            studio.d2d->SetTarget(studio.tiny.Get());
            studio.d2d->BeginDraw();
            ComPtr<ID2D1Bitmap1> program=studio.bitmap(studio.canvasTexture.Get(),false);
            const auto to=D2D1::RectF(0,0,float(SW),float(SH));
            studio.d2d->DrawBitmap(program.Get(),&to,1,D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC);
            check(studio.d2d->EndDraw());
            studio.d2d->SetTarget(nullptr);
            monitor.publish(studio);
        }
        // Read the picture from two frames ago, which the GPU has finished.
        const auto& ready=studio.ring[(drawn<2?0:drawn-2)%3];
        ++drawn;
        D3D11_MAPPED_SUBRESOURCE m{};
        check(studio.ctx->Map(ready.Get(),0,D3D11_MAP_READ,0,&m));
        for (UINT y=0;y<H*3/2;++y) memcpy(frame.data()+y*W,static_cast<BYTE*>(m.pData)+y*m.RowPitch,W);
        studio.ctx->Unmap(ready.Get(),0);
        if (!write()) break;
        if (tick>=nextStats) {
            nextStats=tick+1000;
            fprintf(stderr,"stats %llu %llu\n",n+1,repeated);
        }
    }
    return 0;
} catch (HRESULT hr) { fprintf(stderr,"failed 0x%08lx\n",hr); return 3; }
catch (...) { fputs("failed\n",stderr); return 3; }
