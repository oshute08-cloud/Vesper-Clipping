#define NOMINMAX
#include <windows.h>
#include <mfapi.h>
#include <mfidl.h>
#include <mfreadwrite.h>
#include <wrl/client.h>
#include <wrl/implements.h>
#include <atomic>
#include <cmath>
#include <memory>
#include <mutex>
#include <string>
#include <thread>
#include <vector>

namespace {
using namespace Microsoft::WRL;
void check(HRESULT hr) { if (FAILED(hr)) throw hr; }
struct Runtime {
    HRESULT com=CoInitializeEx(nullptr,COINIT_MULTITHREADED);
    HRESULT mf=SUCCEEDED(com)?MFStartup(MF_VERSION):com;
    ~Runtime() {
        if (SUCCEEDED(mf)) MFShutdown();
        if (SUCCEEDED(com)) CoUninitialize();
    }
};
struct Devices {
    IMFActivate** list{};
    UINT32 count{};
    void scan() {
        ComPtr<IMFAttributes> attr;
        check(MFCreateAttributes(&attr,1));
        check(attr->SetGUID(MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE,MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_GUID));
        check(MFEnumDeviceSources(attr.Get(),&list,&count));
    }
    ~Devices() {
        for (UINT32 i=0;i<count;++i) list[i]->Release();
        CoTaskMemFree(list);
    }
    std::wstring field(UINT32 i,REFGUID key) {
        UINT32 size{};
        check(list[i]->GetStringLength(key,&size));
        std::wstring s(size+1,L'\0');
        check(list[i]->GetString(key,s.data(),size+1,nullptr));
        s.resize(size);
        return s;
    }
};
struct Event {
    HANDLE h=CreateEventW(nullptr,FALSE,FALSE,nullptr);
    ~Event() { if (h) CloseHandle(h); }
};
struct State {
    Event stop;
    std::atomic<bool> failed{};
    std::atomic<UINT> interval{40};
    std::atomic<ULONGLONG> heartbeat{GetTickCount64()};
    std::mutex lock;
    std::vector<BYTE> pixels;
    UINT w{},h{};
    bool fresh{};
};
using Camera=std::shared_ptr<State>;

// Exactly one read outstanding. The callback never waits for the UI or
// retains a reader reference. Stop wakes the owner even on a stalled device.
class Callback final : public RuntimeClass<RuntimeClassFlags<ClassicCom>,IMFSourceReaderCallback> {
public:
    Event ready;
    std::mutex lock;
    ComPtr<IMFSample> sample;
    HRESULT status{};
    DWORD flags{};
    HRESULT STDMETHODCALLTYPE OnReadSample(HRESULT hr,DWORD,DWORD f,LONGLONG,IMFSample* s) override {
        std::lock_guard guard(lock);
        sample=s; status=hr; flags=f;
        SetEvent(ready.h);
        return S_OK;
    }
    HRESULT STDMETHODCALLTYPE OnEvent(DWORD,IMFMediaEvent*) override { return S_OK; }
    HRESULT STDMETHODCALLTYPE OnFlush(DWORD) override { return S_OK; }
};
struct Source {
    ComPtr<IMFMediaSource> media;
    ~Source() { if (media) media->Shutdown(); }
};
constexpr DWORD video=MF_SOURCE_READER_FIRST_VIDEO_STREAM;
void configure(IMFSourceReader* reader,UINT& w,UINT& h,LONG& stride) {
    ComPtr<IMFMediaType> best;
    double score=1e12;
    for (DWORD i=0;i<512;++i) {
        ComPtr<IMFMediaType> type;
        if (FAILED(reader->GetNativeMediaType(video,i,&type))) break;
        UINT32 x{},y{},n{},d{};
        if (FAILED(MFGetAttributeSize(type.Get(),MF_MT_FRAME_SIZE,&x,&y)) ||
            !x || !y || x>1280 || y>720) continue;
        MFGetAttributeRatio(type.Get(),MF_MT_FRAME_RATE,&n,&d);
        const double fps=d?double(n)/d:0.;
        const double cost=std::abs(double(x)-640)+std::abs(double(y)-480)+12.*std::abs(fps-30.);
        if (cost<score) { best=type; score=cost; }
    }
    if (!best) throw E_FAIL;
    check(reader->SetCurrentMediaType(video,nullptr,best.Get()));
    ComPtr<IMFMediaType> rgb;
    check(MFCreateMediaType(&rgb));
    check(rgb->SetGUID(MF_MT_MAJOR_TYPE,MFMediaType_Video));
    check(rgb->SetGUID(MF_MT_SUBTYPE,MFVideoFormat_RGB32));
    check(reader->SetCurrentMediaType(video,nullptr,rgb.Get()));
    ComPtr<IMFMediaType> actual;
    check(reader->GetCurrentMediaType(video,&actual));
    check(MFGetAttributeSize(actual.Get(),MF_MT_FRAME_SIZE,&w,&h));
    if (!w || !h || w>1280 || h>720) throw E_FAIL;
    UINT32 raw{};
    if (SUCCEEDED(actual->GetUINT32(MF_MT_DEFAULT_STRIDE,&raw))) stride=LONG(raw);
    else check(MFGetStrideForBitmapInfoHeader(MFVideoFormat_RGB32.Data1,w,&stride));
}
void convert(IMFSample* sample,UINT w,UINT h,LONG stride,std::vector<BYTE>& pixels) {
    ComPtr<IMFMediaBuffer> buf;
    check(sample->ConvertToContiguousBuffer(&buf));
    ComPtr<IMF2DBuffer2> plane;
    BYTE *top{},*base{};
    DWORD bytes{};
    if (SUCCEEDED(buf.As(&plane))) {
        check(plane->Lock2DSize(MF2DBuffer_LockFlags_Read,&top,&stride,&base,&bytes));
    } else {
        check(buf->Lock(&base,nullptr,&bytes));
        top=base;
        if (stride<0 && -INT64(stride)*(h-1)<bytes) top+=-INT64(stride)*(h-1);
    }
    const INT64 first=top-base, last=first+INT64(stride)*(h-1);
    const bool valid=std::min(first,last)>=0 && std::max(first,last)+4*w<=bytes &&
        std::abs(INT64(stride))>=4*w;
    if (valid) {
        for (UINT y=0;y<h;++y) {
            const auto row=top+INT64(stride)*y;
            auto out=pixels.data()+y*w*4;
            for (UINT x=0;x<w*4;x+=4) {
                out[x]=row[x+2]; out[x+1]=row[x+1]; out[x+2]=row[x]; out[x+3]=255;
            }
        }
    }
    if (plane) plane->Unlock2D(); else buf->Unlock();
    if (!valid) throw E_FAIL;
}
void run(Camera state,std::wstring id) noexcept try {
    Runtime runtime;
    check(runtime.mf);
    Devices devices;
    devices.scan();
    Source source;
    for (UINT32 i=0;i<devices.count;++i) {
        if (devices.field(i,MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_SYMBOLIC_LINK)!=id) continue;
        if (WaitForSingleObject(state->stop.h,0)==WAIT_OBJECT_0 ||
            GetTickCount64()>state->heartbeat.load()+2500) return;
        check(devices.list[i]->ActivateObject(IID_PPV_ARGS(&source.media)));
        break;
    }
    if (!source.media) throw E_FAIL;
    if (WaitForSingleObject(state->stop.h,0)==WAIT_OBJECT_0) return;
    auto callback=Make<Callback>();
    if (!callback || !callback->ready.h) throw E_FAIL;
    ComPtr<IMFAttributes> attributes;
    check(MFCreateAttributes(&attributes,2));
    check(attributes->SetUnknown(MF_SOURCE_READER_ASYNC_CALLBACK,callback.Get()));
    check(attributes->SetUINT32(MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING,TRUE));
    ComPtr<IMFSourceReader> reader;
    check(MFCreateSourceReaderFromMediaSource(source.media.Get(),attributes.Get(),&reader));
    UINT w{},h{};
    LONG stride{};
    configure(reader.Get(),w,h,stride);
    std::vector<BYTE> pixels(w*h*4);
    HANDLE waits[]{state->stop.h,callback->ready.h};
    ULONGLONG next=0,last=GetTickCount64();
    for (;;) {
        if (WaitForSingleObject(state->stop.h,0)==WAIT_OBJECT_0) return;
        check(reader->ReadSample(video,0,nullptr,nullptr,nullptr,nullptr));
        const auto result=WaitForMultipleObjects(2,waits,FALSE,2500);
        if (result==WAIT_OBJECT_0) return;
        const auto now=GetTickCount64();
        if (result!=WAIT_OBJECT_0+1 || now-last>2500 || now>state->heartbeat.load()+2500) throw E_FAIL;
        ComPtr<IMFSample> sample;
        {
            std::lock_guard guard(callback->lock);
            check(callback->status);
            if (callback->flags & (MF_SOURCE_READERF_ERROR|MF_SOURCE_READERF_ENDOFSTREAM|
                MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED)) throw E_FAIL;
            sample=std::move(callback->sample);
        }
        if (!sample) continue;
        last=now;
        if (now<next) continue;
        next=now+state->interval.load();
        convert(sample.Get(),w,h,stride,pixels);
        std::lock_guard guard(state->lock);
        pixels.swap(state->pixels);
        state->w=w; state->h=h; state->fresh=true;
        pixels.resize(w*h*4);
    }
} catch (...) { state->failed=true; }
}

extern "C" int vesper_cameras(void* out,void (*add)(void*,const wchar_t*,const wchar_t*)) noexcept try {
    Runtime runtime;
    check(runtime.mf);
    Devices devices;
    devices.scan();
    for (UINT32 i=0;i<devices.count;++i) {
        auto name=devices.field(i,MF_DEVSOURCE_ATTRIBUTE_FRIENDLY_NAME);
        auto id=devices.field(i,MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_SYMBOLIC_LINK);
        if (!id.empty()) add(out,name.c_str(),id.c_str());
    }
    return 1;
} catch (...) { return 0; }

extern "C" void* vesper_camera_start(const wchar_t* id) noexcept try {
    auto camera=std::make_unique<Camera>(std::make_shared<State>());
    if (!(*camera)->stop.h) return nullptr;
    std::thread(run,*camera,std::wstring(id)).detach();
    return camera.release();
} catch (...) { return nullptr; }

extern "C" void vesper_camera_stop(void* handle) {
    std::unique_ptr<Camera> camera(static_cast<Camera*>(handle));
    SetEvent((*camera)->stop.h);
}
extern "C" int vesper_camera_frame(void* handle,BYTE* dst,UINT capacity,UINT* w,UINT* h,UINT interval) {
    (*static_cast<Camera*>(handle))->interval=interval;
    auto& state=**static_cast<Camera*>(handle);
    state.heartbeat=GetTickCount64();
    if (state.failed) return -1;
    std::lock_guard guard(state.lock);
    if (!state.fresh) return 0;
    if (state.pixels.size()>capacity) return -1;
    memcpy(dst,state.pixels.data(),state.pixels.size());
    *w=state.w; *h=state.h; state.fresh=false;
    return 1;
}
