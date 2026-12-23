#define NOMINMAX
#include <windows.h>
#include <cwchar>
#include <shlobj.h>
#include <shobjidl.h>
#include <mfplay.h>
#include <propkey.h>
#include <wrl/client.h>
#include <new>
using Microsoft::WRL::ComPtr;

namespace {
struct Apartment {
    HRESULT status = CoInitializeEx(nullptr, COINIT_APARTMENTTHREADED);
    ~Apartment() { if (SUCCEEDED(status)) CoUninitialize(); }
};

struct Player {
    Apartment apartment;
    HWND surface{};
    ComPtr<IMFPMediaPlayer> media;
    ~Player() {
        if (media) { media->Shutdown(); media.Reset(); }
        if (IsWindow(surface)) DestroyWindow(surface);
    }
};
}

extern "C" {
int vesper_folder(HWND owner, int pick, wchar_t* out, size_t count) {
    Apartment apartment;
    PWSTR path = nullptr;
    if (pick) {
        ComPtr<IFileOpenDialog> dialog;
        if (FAILED(CoCreateInstance(CLSID_FileOpenDialog, nullptr, CLSCTX_INPROC_SERVER,
                                    IID_PPV_ARGS(&dialog)))) return -1;
        if (FAILED(dialog->SetOptions(FOS_PICKFOLDERS | FOS_PATHMUSTEXIST |
                    FOS_FORCEFILESYSTEM | FOS_DONTADDTORECENT))) return -1;
        dialog->SetTitle(L"Choose Vesper clip folder");
        dialog->SetOkButtonLabel(L"Use folder");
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

// A single background worker asks the Windows thumbnail cache for visible files.
int vesper_thumbnail(const wchar_t* path, unsigned char* pixels, unsigned int* width,
                     unsigned int* height, double* duration) {
    Apartment apartment;
    ComPtr<IShellItem2> item;
    if (FAILED(SHCreateItemFromParsingName(path, nullptr, IID_PPV_ARGS(&item)))) return 0;
    ULONGLONG ticks{};
    if (SUCCEEDED(item->GetUInt64(PKEY_Media_Duration,&ticks))) *duration = ticks / 1.e7;
    ComPtr<IShellItemImageFactory> factory;
    HBITMAP image{};
    if (FAILED(item.As(&factory)) ||
        FAILED(factory->GetImage({480,270},SIIGBF_THUMBNAILONLY,&image))) return 0;
    BITMAP bm{};
    int ok = 0;
    if (GetObjectW(image,sizeof(bm),&bm) && bm.bmWidth > 0 && bm.bmWidth <= 480 &&
        bm.bmHeight > 0 && bm.bmHeight <= 270) {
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

// Media Foundation presents directly to a child of the current Vesper window.
// Only the window thread creates, controls and destroys this object.
Player* vesper_open(HWND owner, const wchar_t* path) {
    if (!IsWindow(owner)) return nullptr;
    auto* p = new(std::nothrow) Player;
    if (!p) return nullptr;
    p->surface = CreateWindowExW(0,L"STATIC",nullptr,WS_CHILD|WS_DISABLED|SS_BLACKRECT,
        0,0,640,360,owner,nullptr,GetModuleHandleW(nullptr),nullptr);
    if (!p->surface || FAILED(MFPCreateMediaPlayer(path,TRUE,0,nullptr,p->surface,&p->media))) {
        delete p;
        return nullptr;
    }
    return p;
}
void vesper_close(Player* p) { delete p; }
void vesper_place(Player* p, int x, int y, int w, int h) {
    SetWindowPos(p->surface,HWND_TOP,x,y,w,h,SWP_NOACTIVATE|SWP_SHOWWINDOW);
    p->media->UpdateVideo();
}
int vesper_state(Player* p, double* position, double* duration) {
    MFP_MEDIAPLAYER_STATE state{};
    if (FAILED(p->media->GetState(&state))) return -1;
    PROPVARIANT value{};
    if (SUCCEEDED(p->media->GetPosition(GUID_NULL,&value))) *position = value.hVal.QuadPart / 1.e7;
    PropVariantClear(&value);
    if (SUCCEEDED(p->media->GetDuration(GUID_NULL,&value))) *duration = value.hVal.QuadPart / 1.e7;
    PropVariantClear(&value);
    return static_cast<int>(state);
}
int vesper_control(Player* p, int action, double value) {
    auto* media = p->media.Get();
    switch (action) {
        case 0: return SUCCEEDED(media->Pause());
        case 1: return SUCCEEDED(media->Play());
        case 2: {
            PROPVARIANT time{};
            time.vt=VT_I8;
            time.hVal.QuadPart=static_cast<LONGLONG>(value*1.e7);
            return SUCCEEDED(media->SetPosition(GUID_NULL,&time));
        }
        case 3: return SUCCEEDED(media->SetMute(value!=0));
        case 4: return SUCCEEDED(media->SetRate(static_cast<float>(value)));
        case 5: return SUCCEEDED(media->FrameStep());
        default: return 0;
    }
}
}
