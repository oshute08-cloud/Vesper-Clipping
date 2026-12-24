#define NOMINMAX
#include <windows.h>
#include "../../lab/framing.h"
#include <cwchar>
#include <shlobj.h>
#include <shobjidl.h>
#include <mfplay.h>
#include <algorithm>
#include <array>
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
    ComPtr<IMFPMediaItem> item;
    DWORD tracks{};
    std::array<DWORD,4> audio{};
    bool videoSelected() const {
        BOOL present{},enabled{};
        return item && SUCCEEDED(item->HasVideo(&present,&enabled)) && present && enabled;
    }
    bool identifyStreams(DWORD count) {
        // Vesper writes video first, then Mix and the isolated tracks. The
        // Windows MP4 source can enumerate the entire list backwards. Use
        // the position of the single video stream to detect that ordering.
        if (count>audio.size() || !videoSelected()) return false;
        for (DWORD i=0;i<=count;++i) {
            BOOL selected{};
            if (FAILED(item->GetStreamSelection(i,&selected))) return false;
            if (selected) {
                if (FAILED(item->SetStreamSelection(i,FALSE))) return false;
                BOOL present{},enabled{};
                const auto hr=item->HasVideo(&present,&enabled);
                if (FAILED(item->SetStreamSelection(i,TRUE)) || FAILED(hr) || !present) return false;
                if (!enabled) {
                    if (i==count) std::reverse(audio.begin(),audio.begin()+tracks);
                    else if (i!=0) return false;
                    continue;
                }
            }
            if (tracks>=count) return false;
            audio[tracks++]=i;
        }
        return tracks==count && videoSelected();
    }
    bool select(DWORD track) {
        if (!item || track>=tracks) return false;
        for (DWORD i=0;i<tracks;++i) {
            if (FAILED(item->SetStreamSelection(audio[i],i==track))) return false;
        }
        return videoSelected() && SUCCEEDED(media->SetMediaItem(item.Get()));
    }
    ~Player() {
        item.Reset();
        if (media) { media->Shutdown(); media.Reset(); }
        if (IsWindow(surface)) DestroyWindow(surface);
    }
};
}

extern "C" {
int vesper_framing(int width,int height,int mode,int zoom,int x,int y,RECT* crop,RECT* canvas) {
    try {
        const Framing frame(width,height,mode,zoom,x,y);
        *crop=frame.source;
        *canvas=frame.target;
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
        const bool picture=pick==2 || pick==3;
        if (FAILED(dialog->SetOptions((picture ? FOS_FILEMUSTEXIST : FOS_PICKFOLDERS) |
                    FOS_PATHMUSTEXIST | FOS_FORCEFILESYSTEM | FOS_DONTADDTORECENT))) return -1;
        const COMDLG_FILTERSPEC files[]={{L"Pictures",L"*.png;*.jpg;*.jpeg"}};
        if (picture && FAILED(dialog->SetFileTypes(1,files))) return -1;
        dialog->SetTitle(pick==3 ? L"Choose a clip overlay" : picture ? L"Choose a Vesper background" : L"Choose Vesper clip folder");
        dialog->SetOkButtonLabel(picture ? L"Use picture" : L"Use folder");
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
Player* vesper_open(HWND owner, const wchar_t* path, unsigned tracks) {
    if (!IsWindow(owner)) return nullptr;
    auto* p = new(std::nothrow) Player;
    if (!p) return nullptr;
    p->surface = CreateWindowExW(0,L"STATIC",nullptr,WS_CHILD|WS_DISABLED|SS_BLACKRECT,
        0,0,640,360,owner,nullptr,GetModuleHandleW(nullptr),nullptr);
    if (!p->surface || FAILED(MFPCreateMediaPlayer(tracks?nullptr:path,!tracks,0,nullptr,p->surface,&p->media))) {
        delete p;
        return nullptr;
    }
    if (tracks) {
        DWORD count{};
        if (FAILED(p->media->CreateMediaItemFromURL(path,TRUE,0,&p->item)) ||
            FAILED(p->item->GetNumberOfStreams(&count)) || count!=tracks+1) {
            delete p;
            return nullptr;
        }
        if (!p->identifyStreams(tracks)) {
            delete p;
            return nullptr;
        }
    }
    if (tracks && (!p->select(0) || FAILED(p->media->Play()))) {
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
        case 6: return p->select(static_cast<DWORD>(value));
        case 7: {
            SIZE size{};
            return p->videoSelected() && SUCCEEDED(media->GetNativeVideoSize(&size,nullptr)) &&
                   size.cx>0 && size.cy>0;
        }
        case 8: {
            ComPtr<IMFPMediaItem> item;
            if (FAILED(media->GetMediaItem(&item)) || !item) return -1;
            int selected=-1;
            for (DWORD i=0;i<p->tracks;++i) {
                BOOL enabled{};
                if (FAILED(item->GetStreamSelection(p->audio[i],&enabled))) return -1;
                if (enabled) { if (selected!=-1) return -1; selected=int(i); }
            }
            return selected;
        }
        default: return 0;
    }
}
}
