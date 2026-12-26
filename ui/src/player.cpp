#define NOMINMAX
#include <windows.h>
#include "../../lab/framing.h"
#include <cwchar>
#include <shlobj.h>
#include <shobjidl.h>
#include <d3d11_4.h>
#include <dxgi1_6.h>
#include <mfapi.h>
#include <mfidl.h>
#include <mfmediaengine.h>
#include <timeapi.h>
#include <gl/GL.h>
#include <algorithm>
#include <atomic>
#include <cmath>
#include <type_traits>
#include <vector>
#include <propkey.h>
#include <wrl/client.h>
#include <new>
#include "decoder.h"
#include "joined.h"
using Microsoft::WRL::ComPtr;

namespace {
struct Apartment {
    HRESULT status = CoInitializeEx(nullptr, COINIT_APARTMENTTHREADED);
    ~Apartment() { if (SUCCEEDED(status)) CoUninitialize(); }
};

// Media Engine reports from its own threads and may outlive the clip briefly.
class Notify final : public IMFMediaEngineNotify {
    std::atomic<ULONG> refs{1};
public:
    std::atomic<bool> loaded{}, failed{};
    HRESULT STDMETHODCALLTYPE QueryInterface(REFIID id, void** out) override {
        if (id!=__uuidof(IUnknown) && id!=__uuidof(IMFMediaEngineNotify)) { *out=nullptr; return E_NOINTERFACE; }
        *out=this;
        AddRef();
        return S_OK;
    }
    ULONG STDMETHODCALLTYPE AddRef() override { return ++refs; }
    ULONG STDMETHODCALLTYPE Release() override {
        const auto left=--refs;
        if (!left) delete this;
        return left;
    }
    HRESULT STDMETHODCALLTYPE EventNotify(DWORD event, DWORD_PTR, DWORD) override {
        if (event==MF_MEDIA_ENGINE_EVENT_CANPLAY) loaded=true;
        if (event==MF_MEDIA_ENGINE_EVENT_ERROR) failed=true;
        return S_OK;
    }
};

// WGL_NV_DX_interop2 shares the decoded texture with OpenGL on the GPU.
struct Interop {
    HANDLE (WINAPI *open)(void*){};
    BOOL (WINAPI *close)(HANDLE){};
    HANDLE (WINAPI *attach)(HANDLE,void*,GLuint,GLenum,GLenum){};
    BOOL (WINAPI *detach)(HANDLE,HANDLE){};
    BOOL (WINAPI *lock)(HANDLE,GLint,HANDLE*){};
    BOOL (WINAPI *unlock)(HANDLE,GLint,HANDLE*){};
    bool load() {
        const auto get=[](auto& f, const char* name) {
            f=reinterpret_cast<std::decay_t<decltype(f)>>(wglGetProcAddress(name));
            return f!=nullptr;
        };
        return get(open,"wglDXOpenDeviceNV") && get(close,"wglDXCloseDeviceNV") &&
               get(attach,"wglDXRegisterObjectNV") && get(detach,"wglDXUnregisterObjectNV") &&
               get(lock,"wglDXLockObjectsNV") && get(unlock,"wglDXUnlockObjectsNV");
    }
};

// Every new device leaves several megabytes behind in the driver, even after
// its last release. Clips therefore share one, which is trimmed between them.
// Media Foundation stays started for the same reason: a full stop ends its
// worker threads, and the driver keeps memory for each one ever started.
// Window thread only. The process exit releases both.
// They also share its manager, which a kept decoder belongs to.
bool adopt(ComPtr<ID3D11Device>& device, ComPtr<ID3D11DeviceContext>& context, ComPtr<IMFDXGIDeviceManager>& manager) {
    static bool started{};
    static ID3D11Device* kept{};
    static IMFDXGIDeviceManager* shared{};
    if (!started) {
        started=SUCCEEDED(MFStartup(MF_VERSION));
        if (started) decoder::enlist();
    }
    if (!started) return false;
    if (kept && FAILED(kept->GetDeviceRemovedReason())) {
        decoder::clear();
        shared->Release();
        shared=nullptr;
        kept->Release();
        kept=nullptr;
    }
    if (!kept) {
        ComPtr<ID3D11Device> fresh;
        ComPtr<IMFDXGIDeviceManager> owner;
        UINT token{};
        if (FAILED(D3D11CreateDevice(nullptr,D3D_DRIVER_TYPE_HARDWARE,nullptr,
                D3D11_CREATE_DEVICE_BGRA_SUPPORT|D3D11_CREATE_DEVICE_VIDEO_SUPPORT,nullptr,0,
                D3D11_SDK_VERSION,&fresh,nullptr,nullptr)) ||
            FAILED(MFCreateDXGIDeviceManager(&token,&owner)) ||
            FAILED(owner->ResetDevice(fresh.Get(),token))) return false;
        kept=fresh.Detach();
        shared=owner.Detach();
    }
    manager=shared;
    device=kept;
    device->GetImmediateContext(&context);
    return true;
}
// A decoder holds video memory, so do not keep it once no clip was open for a
// while. The timer runs in the window's message loop.
UINT_PTR idle{};
int opened{};
void CALLBACK rest(HWND, UINT, UINT_PTR, DWORD) {
    KillTimer(nullptr,idle);
    idle=0;
    decoder::clear();
}
// Return freed heap pages to Windows, instead of keeping them for reuse.
void compact() {
    HEAP_OPTIMIZE_RESOURCES_INFORMATION all{HEAP_OPTIMIZE_RESOURCES_CURRENT_VERSION,0};
    HeapSetInformation(nullptr,HeapOptimizeResources,&all,sizeof(all));
    HeapCompact(GetProcessHeap(),0);
}

// Files as File Explorer hands them over. `files` holds one path after the
// other, each with its own end, and one more end after the last.
HRESULT carry(const wchar_t* files, IDataObject** out) {
    std::vector<PIDLIST_ABSOLUTE> ids;
    HRESULT hr=S_OK;
    for (auto path=files; *path && SUCCEEDED(hr); path+=wcslen(path)+1) {
        PIDLIST_ABSOLUTE id{};
        hr=SHParseDisplayName(path,nullptr,&id,0,nullptr);
        if (SUCCEEDED(hr)) ids.push_back(id);
    }
    ComPtr<IShellItemArray> items;
    if (SUCCEEDED(hr)) hr=SHCreateShellItemArrayFromIDLists(static_cast<UINT>(ids.size()),
        const_cast<PCIDLIST_ABSOLUTE*>(ids.data()),&items);
    if (SUCCEEDED(hr)) hr=items->BindToHandler(nullptr,BHID_DataObject,IID_PPV_ARGS(out));
    for (auto id : ids) CoTaskMemFree(id);
    return hr;
}

// Created, controlled and destroyed on the window thread. Frames stay on the
// GPU and are drawn by the app, so controls can sit on top of the picture.
struct Player {
    Apartment apartment;
    ComPtr<Notify> notify;
    ComPtr<ID3D11Device> device;
    ComPtr<ID3D11DeviceContext> context;
    ComPtr<IMFDXGIDeviceManager> manager;
    ComPtr<IMFMediaEngineEx> engine;
    ComPtr<ID3D11Texture2D> frame, staging;
    DWORD width{}, height{};
    std::vector<DWORD> audio;
    bool mapped{}, precise{}, copying{};
    Interop gl;
    HANDLE bridge{}, shared{};

    Player() {
        ++opened;
        if (idle) KillTimer(nullptr,idle);
        idle=0;
    }
    // `row` is a video made of several files. Otherwise `path` is one.
    bool open(const wchar_t* path, IMFByteStream* row=nullptr) {
        if (!adopt(device,context,manager)) return false;
        ComPtr<ID3D11Multithread> shared_context;
        if (FAILED(context.As(&shared_context))) return false;
        shared_context->SetMultithreadProtected(TRUE);
        ComPtr<IMFMediaEngineClassFactory> factory;
        ComPtr<IMFAttributes> settings;
        ComPtr<IMFMediaEngine> basic;
        notify.Attach(new(std::nothrow) Notify);
        if (!notify ||
            FAILED(CoCreateInstance(CLSID_MFMediaEngineClassFactory,nullptr,CLSCTX_ALL,IID_PPV_ARGS(&factory))) ||
            FAILED(MFCreateAttributes(&settings,3)) ||
            FAILED(settings->SetUnknown(MF_MEDIA_ENGINE_CALLBACK,notify.Get())) ||
            FAILED(settings->SetUnknown(MF_MEDIA_ENGINE_DXGI_MANAGER,manager.Get())) ||
            FAILED(settings->SetUINT32(MF_MEDIA_ENGINE_VIDEO_OUTPUT_FORMAT,DXGI_FORMAT_B8G8R8A8_UNORM)) ||
            FAILED(factory->CreateInstance(0,settings.Get(),&basic)) || FAILED(basic.As(&engine))) return false;
        BSTR url=SysAllocString(path);
        if (!url) return false;
        const auto hr=row ? engine->SetSourceFromByteStream(row,url) : engine->SetSource(url);
        SysFreeString(url);
        return SUCCEEDED(hr);
    }
    // Vesper writes video first, then Mix and the isolated tracks. The Windows
    // MP4 source can enumerate the entire list backwards.
    void identify() {
        if (mapped || !notify->loaded) return;
        mapped=true;
        DWORD count{}, video=0;
        if (FAILED(engine->GetNumberOfStreams(&count))) count=0;
        for (DWORD i=0;i<count;++i) {
            PROPVARIANT type{};
            if (SUCCEEDED(engine->GetStreamAttribute(i,MF_MT_MAJOR_TYPE,&type)) && type.vt==VT_CLSID) {
                if (*type.puuid==MFMediaType_Audio) audio.push_back(i);
                if (*type.puuid==MFMediaType_Video) video=i;
            }
            PropVariantClear(&type);
        }
        if (!audio.empty() && video>audio.back()) std::reverse(audio.begin(),audio.end());
        // Windows may start on any track. Choose Mix before the first sample.
        if (audio.size()>1) select(0);
        engine->Play();
    }
    bool select(DWORD track) {
        if (track>=audio.size()) return false;
        for (DWORD i=0;i<audio.size();++i)
            if (FAILED(engine->SetStreamSelection(audio[i],i==track))) return false;
        return SUCCEEDED(engine->ApplyStreamSelections());
    }
    // Media Engine schedules frames with ordinary waits. The default Windows
    // timer step drops most frames above 1x, so refine it only while playing.
    void pace(bool on) {
        if (on!=precise) on ? timeBeginPeriod(1) : timeEndPeriod(1);
        precise=on;
    }
    // After a frame step, Windows drops a seek to the frame just before it and
    // reports success. Leaving the area first makes the same seek take effect.
    bool seek(double seconds) {
        const auto go=[&](double to) {
            return SUCCEEDED(engine->SetCurrentTimeEx(to,MF_MEDIA_ENGINE_SEEK_MODE_NORMAL));
        };
        if (!go(seconds)) return false;
        if (engine->IsSeeking()) return true;
        return go(seconds>0.2 ? seconds-0.1 : seconds+0.1) && go(seconds);
    }
    bool prepare() {
        if (frame) return true;
        if (FAILED(engine->GetNativeVideoSize(&width,&height)) || !width || !height) return false;
        D3D11_TEXTURE2D_DESC desc{width,height,1,1,DXGI_FORMAT_B8G8R8A8_UNORM,{1,0},D3D11_USAGE_DEFAULT,
                                  D3D11_BIND_RENDER_TARGET|D3D11_BIND_SHADER_RESOURCE,0,0};
        return SUCCEEDED(device->CreateTexture2D(&desc,nullptr,&frame));
    }
    bool share(GLuint texture) {
        if (shared) return true;
        if (copying) return false;
        if (gl.load() && (bridge=gl.open(device.Get()))!=nullptr)
            shared=gl.attach(bridge,frame.Get(),texture,GL_TEXTURE_2D,0);
        copying=!shared;
        return !copying;
    }
    // Other drivers: one copy through system memory.
    bool upload(GLuint texture) {
        if (!staging) {
            D3D11_TEXTURE2D_DESC desc{};
            frame->GetDesc(&desc);
            desc.Usage=D3D11_USAGE_STAGING;
            desc.BindFlags=0;
            desc.CPUAccessFlags=D3D11_CPU_ACCESS_READ;
            if (FAILED(device->CreateTexture2D(&desc,nullptr,&staging))) return false;
        }
        context->CopyResource(staging.Get(),frame.Get());
        D3D11_MAPPED_SUBRESOURCE data{};
        if (FAILED(context->Map(staging.Get(),0,D3D11_MAP_READ,0,&data))) return false;
        glBindTexture(GL_TEXTURE_2D,texture);
        glPixelStorei(GL_UNPACK_ROW_LENGTH,data.RowPitch/4);
        glTexImage2D(GL_TEXTURE_2D,0,GL_RGBA8,width,height,0,GL_BGRA_EXT,GL_UNSIGNED_BYTE,data.pData);
        glPixelStorei(GL_UNPACK_ROW_LENGTH,0);
        glBindTexture(GL_TEXTURE_2D,0);
        context->Unmap(staging.Get(),0);
        return true;
    }
    ~Player() {
        pace(false);
        if (shared) gl.detach(bridge,shared);
        if (bridge) gl.close(bridge);
        if (engine) engine->Shutdown();
        engine.Reset();
        frame.Reset();
        staging.Reset();
        manager.Reset();
        ComPtr<IDXGIDevice3> memory;
        if (context && SUCCEEDED(device.As(&memory))) {
            context->ClearState();
            context->Flush();
            memory->Trim();
        }
        context.Reset();
        device.Reset();
        compact();
        if (!--opened) idle=SetTimer(nullptr,0,30000,rest);
    }
};
}

extern "C" {
int vesper_framing(int width,int height,int mode,int zoom,int x,int y,RECT* crop,RECT* target,int* wide,int* high) {
    try {
        // As the recorder decides when it starts with this source.
        const auto canvas=Canvas::of(width,height);
        const Framing frame(width,height,mode,zoom,x,y,canvas);
        *crop=frame.source;
        *target=frame.target;
        *wide=canvas.w;
        *high=canvas.h;
        return 1;
    } catch (...) { return 0; }
}
int vesper_folder(HWND owner, int pick, wchar_t* out, size_t count) {
    Apartment apartment;
    PWSTR path = nullptr;
    if (pick) {
        ComPtr<IFileOpenDialog> dialog;
        if (FAILED(CoCreateInstance(CLSID_FileOpenDialog, nullptr, CLSCTX_INPROC_SERVER,
                                    IID_PPV_ARGS(&dialog)))) return -1;
        const bool picture=pick==2 || pick==3 || pick==6, table=pick==4, song=pick==5, clip=pick==7, file=picture || table || song || clip;
        if (FAILED(dialog->SetOptions((file ? FOS_FILEMUSTEXIST : FOS_PICKFOLDERS) |
                    FOS_PATHMUSTEXIST | FOS_FORCEFILESYSTEM | FOS_DONTADDTORECENT))) return -1;
        const COMDLG_FILTERSPEC files[]={{L"Pictures",L"*.png;*.jpg;*.jpeg"}};
        const COMDLG_FILTERSPEC tables[]={{L"Colour tables",L"*.cube"}};
        const COMDLG_FILTERSPEC songs[]={{L"Songs and sounds",L"*.mp3;*.m4a;*.aac;*.wav;*.flac;*.ogg;*.opus;*.wma;*.mp4;*.mov;*.webm;*.mkv"}};
        const COMDLG_FILTERSPEC clips[]={{L"Videos",L"*.mp4;*.mov;*.m4v"}};
        if (file && FAILED(dialog->SetFileTypes(1,clip ? clips : song ? songs : table ? tables : files))) return -1;
        dialog->SetTitle(clip ? L"Choose a clip to add" : song ? L"Choose a song" : pick==6 ? L"Choose a picture" : table ? L"Choose a colour table" : pick==3 ? L"Choose a clip overlay" : picture ? L"Choose a Vesper background" : pick==8 ? L"Choose where Vesper goes" : L"Choose Vesper clip folder");
        dialog->SetOkButtonLabel(clip ? L"Add clip" : song ? L"Use song" : table ? L"Use table" : picture ? L"Use picture" : L"Use folder");
        const HRESULT hr = dialog->Show(owner);
        if (hr == HRESULT_FROM_WIN32(ERROR_CANCELLED)) return 0;
        ComPtr<IShellItem> item;
        if (FAILED(hr) || FAILED(dialog->GetResult(&item)) ||
            FAILED(item->GetDisplayName(SIGDN_FILESYSPATH, &path))) return -1;
    } else if (FAILED(SHGetKnownFolderPath(FOLDERID_Videos, 0, nullptr, &path))) return -1;
    const size_t len = wcslen(path);
    if (len < count) std::wmemcpy(out, path, len);
    CoTaskMemFree(path);
    return len < count ? static_cast<int>(len) : -1;
}

// The fastest graphics card, its maker's number and its own memory.
int vesper_card(wchar_t* name, size_t count, unsigned* vendor, unsigned long long* bytes) {
    ComPtr<IDXGIFactory6> factory;
    ComPtr<IDXGIAdapter1> card;
    DXGI_ADAPTER_DESC1 about{};
    if (FAILED(CreateDXGIFactory1(IID_PPV_ARGS(&factory))) ||
        FAILED(factory->EnumAdapterByGpuPreference(0,DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE,IID_PPV_ARGS(&card))) ||
        FAILED(card->GetDesc1(&about))) return 0;
    wcsncpy_s(name,count,about.Description,_TRUNCATE);
    *vendor=about.VendorId;
    *bytes=about.DedicatedVideoMemory;
    return 1;
}

// The desktop or the Start menu's programs, for the installer.
int vesper_place(int which, wchar_t* out, size_t count) {
    PWSTR path=nullptr;
    if (FAILED(SHGetKnownFolderPath(which ? FOLDERID_Programs : FOLDERID_Desktop,0,nullptr,&path))) return 0;
    const size_t len=wcslen(path);
    if (len<count) std::wmemcpy(out,path,len);
    CoTaskMemFree(path);
    return len<count ? static_cast<int>(len) : 0;
}
int vesper_link(const wchar_t* file, const wchar_t* target, const wchar_t* args, const wchar_t* folder, const wchar_t* about) {
    Apartment apartment;
    ComPtr<IShellLinkW> link;
    ComPtr<IPersistFile> save;
    return SUCCEEDED(CoCreateInstance(CLSID_ShellLink,nullptr,CLSCTX_INPROC_SERVER,IID_PPV_ARGS(&link))) &&
        SUCCEEDED(link->SetPath(target)) && SUCCEEDED(link->SetArguments(args)) &&
        SUCCEEDED(link->SetWorkingDirectory(folder)) && SUCCEEDED(link->SetDescription(about)) &&
        SUCCEEDED(link->SetIconLocation(target,0)) && SUCCEEDED(link.As(&save)) && SUCCEEDED(save->Save(file,TRUE));
}

// Drag files to another program. Returns once they are dropped or the drag is
// cancelled. Only ever offers a copy, so nothing can take a clip away.
int vesper_drag(HWND owner, const wchar_t* files) {
    ComPtr<IDataObject> data;
    DWORD effect{};
    return SUCCEEDED(carry(files,&data)) &&
           SUCCEEDED(SHDoDragDrop(owner,data.Get(),nullptr,DROPEFFECT_COPY,&effect));
}
// The files that another program would get, for checks. Same list as above.
int vesper_carried(const wchar_t* files, wchar_t* out, size_t count) {
    Apartment apartment;
    ComPtr<IDataObject> data;
    FORMATETC format{CF_HDROP,nullptr,DVASPECT_CONTENT,-1,TYMED_HGLOBAL};
    STGMEDIUM medium{};
    if (FAILED(carry(files,&data)) || FAILED(data->GetData(&format,&medium))) return 0;
    const auto drop=static_cast<HDROP>(medium.hGlobal);
    const UINT n=DragQueryFileW(drop,UINT_MAX,nullptr,0);
    size_t used=0;
    for (UINT i=0;i<n && used<count;++i)
        used+=DragQueryFileW(drop,i,out+used,static_cast<UINT>(count-used))+1;
    ReleaseStgMedium(&medium);
    return static_cast<int>(n);
}

// A single background worker asks the Windows thumbnail cache for visible files.
// `width` and `height` hold the most it may have, and get what it has.
int vesper_thumbnail(const wchar_t* path, unsigned char* pixels, unsigned int* width,
                     unsigned int* height, double* duration) {
    const LONG w=static_cast<LONG>(*width), tall=static_cast<LONG>(*height);
    Apartment apartment;
    ComPtr<IShellItem2> item;
    if (FAILED(SHCreateItemFromParsingName(path, nullptr, IID_PPV_ARGS(&item)))) return 0;
    ULONGLONG ticks{};
    if (SUCCEEDED(item->GetUInt64(PKEY_Media_Duration,&ticks))) *duration = ticks / 1.e7;
    ComPtr<IShellItemImageFactory> factory;
    HBITMAP image{};
    if (FAILED(item.As(&factory)) ||
        FAILED(factory->GetImage({w,tall},SIIGBF_THUMBNAILONLY,&image))) return 0;
    BITMAP bm{};
    int ok = 0;
    if (GetObjectW(image,sizeof(bm),&bm) && bm.bmWidth > 0 && bm.bmWidth <= w &&
        bm.bmHeight > 0 && bm.bmHeight <= tall) {
        BITMAPINFO info{};
        auto& h = info.bmiHeader;
        h.biSize = sizeof(h);
        h.biWidth = bm.bmWidth;
        h.biHeight = -bm.bmHeight;
        h.biPlanes = 1;
        h.biBitCount = 32;
        HDC dc = GetDC(nullptr);
        if (GetDIBits(dc,image,0,bm.bmHeight,pixels,&info,DIB_RGB_COLORS)==bm.bmHeight) {
            *width = bm.bmWidth;
            *height = bm.bmHeight;
            ok = 1;
        }
        ReleaseDC(nullptr,dc);
    }
    DeleteObject(image);
    return ok;
}

Player* vesper_open(const wchar_t* path) {
    auto* p=new(std::nothrow) Player;
    if (p && !p->open(path)) { delete p; p=nullptr; }
    return p;
}
// A video that is made of these pieces of files, see strip.rs.
Player* vesper_open_row(const unsigned char* data, size_t size, const wchar_t* const* files, int count,
                        const joined::Piece* pieces, int length) {
    ComPtr<IMFByteStream> row;
    if (FAILED(joined::Stream::make(data,size,files,count,pieces,length,&row))) return nullptr;
    auto* p=new(std::nothrow) Player;
    if (p && !p->open(L"timeline.mp4",row.Get())) { delete p; p=nullptr; }
    return p;
}
// Blue, green and red in the middle of 16 equal columns, for checks.
int vesper_columns(Player* p, unsigned char* out) {
    if (!p->frame) return 0;
    D3D11_TEXTURE2D_DESC desc{};
    p->frame->GetDesc(&desc);
    desc.Usage=D3D11_USAGE_STAGING;
    desc.BindFlags=desc.MiscFlags=0;
    desc.CPUAccessFlags=D3D11_CPU_ACCESS_READ;
    ComPtr<ID3D11Texture2D> copy;
    D3D11_MAPPED_SUBRESOURCE data{};
    if (FAILED(p->device->CreateTexture2D(&desc,nullptr,&copy))) return 0;
    p->context->CopyResource(copy.Get(),p->frame.Get());
    if (FAILED(p->context->Map(copy.Get(),0,D3D11_MAP_READ,0,&data))) return 0;
    const auto* row=static_cast<const unsigned char*>(data.pData)+size_t(desc.Height/2)*data.RowPitch;
    for (UINT i=0;i<16;++i) memcpy(out+3*i,row+(desc.Width*(2*i+1)/32)*4,3);
    p->context->Unmap(copy.Get(),0);
    return 1;
}
void vesper_close(Player* p) { delete p; }
void vesper_compact() { compact(); }
// 0 loading, 1 ended, 2 playing, 3 paused, -1 failed.
int vesper_state(Player* p, double* position, double* duration, double* fps, unsigned* tracks) {
    if (p->notify->failed) return -1;
    if (!p->notify->loaded) return 0;
    p->identify();
    *tracks=static_cast<unsigned>(p->audio.size());
    *position=p->engine->GetCurrentTime();
    const double length=p->engine->GetDuration();
    *duration=std::isfinite(length) ? length : 0;
    if (*fps<=0) {
        DWORD count{};
        p->engine->GetNumberOfStreams(&count);
        for (DWORD i=0;i<count;++i) {
            PROPVARIANT rate{};
            if (SUCCEEDED(p->engine->GetStreamAttribute(i,MF_MT_FRAME_RATE,&rate)) && rate.vt==VT_UI8 && rate.uhVal.LowPart)
                *fps=double(rate.uhVal.HighPart)/rate.uhVal.LowPart;
            PropVariantClear(&rate);
        }
    }
    const bool ended=p->engine->IsEnded(), paused=p->engine->IsPaused();
    p->pace(!ended && !paused);
    return ended ? 1 : paused ? 3 : 2;
}
// Take the next due frame. 0 none, 1 locked for OpenGL until vesper_unlock,
// 2 uploaded, 3 taken without an OpenGL target.
int vesper_frame(Player* p, unsigned texture, double* stamp, unsigned* width, unsigned* height) {
    LONGLONG ticks{};
    if (!p->notify->loaded || p->engine->OnVideoStreamTick(&ticks)!=S_OK || !p->prepare()) return 0;
    const MFVideoNormalizedRect all{0,0,1,1};
    const RECT target{0,0,LONG(p->width),LONG(p->height)};
    const MFARGB black{0,0,0,255};
    if (FAILED(p->engine->TransferVideoFrame(p->frame.Get(),&all,&target,&black))) return 0;
    *stamp=ticks/1.e7;
    *width=p->width;
    *height=p->height;
    if (!texture) return 3;
    if (p->share(texture)) return p->gl.lock(p->bridge,1,&p->shared) ? 1 : 0;
    return p->upload(texture) ? 2 : 0;
}
void vesper_unlock(Player* p) { p->gl.unlock(p->bridge,1,&p->shared); }
int vesper_control(Player* p, int action, double value) {
    auto* engine=p->engine.Get();
    switch (action) {
        case 0: return SUCCEEDED(engine->Pause());
        case 1: return SUCCEEDED(engine->Play());
        case 2: return p->seek(value);
        case 3: return SUCCEEDED(engine->SetMuted(value!=0));
        case 4: return SUCCEEDED(engine->SetPlaybackRate(value));
        case 5: return SUCCEEDED(engine->FrameStep(TRUE));
        case 6: return p->select(static_cast<DWORD>(value));
        case 7: return engine->IsSeeking();
        case 8: {
            int selected=-1;
            for (size_t i=0;i<p->audio.size();++i) {
                BOOL enabled{};
                if (FAILED(engine->GetStreamSelection(p->audio[i],&enabled))) return -1;
                if (enabled) { if (selected!=-1) return -1; selected=int(i); }
            }
            return selected;
        }
        case 9: return SUCCEEDED(engine->SetVolume(std::clamp(value,0.,1.)));
        default: return 0;
    }
}
}
