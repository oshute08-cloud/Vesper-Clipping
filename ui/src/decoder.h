// Windows starts new threads in its H.264 decoder for every clip, and NVIDIA's
// OpenGL driver keeps 64 KB for each thread that starts once a window has been
// drawn. So the player keeps its decoder and hands it to the next clip.
//
// Media Foundation asks a factory registered for this process only. What it
// gets is a thin wrapper, which holds back the calls that would stop and start
// the threads without changing anything.
#pragma once
#include <windows.h>
#include <mfapi.h>
#include <mfidl.h>
#include <mferror.h>
#include <mftransform.h>
#include <wmcodecdsp.h>
#include <wrl/client.h>
#include <algorithm>
#include <atomic>
#include <memory>
#include <mutex>
#include <new>
#include <vector>

namespace decoder {
using Microsoft::WRL::ComPtr;

struct Kept {
    ComPtr<IMFTransform> decoder;
    ULONG_PTR manager{};
    bool streaming{}, busy{}, broken{};
};
// Enough for a clip and the one waiting behind a cut.
constexpr size_t SPARE=2;
struct Pool {
    std::mutex lock;
    std::vector<std::shared_ptr<Kept>> all;
};
inline Pool& pool() { static Pool p; return p; }
// Drop every decoder which plays nothing now.
inline void clear() {
    std::vector<std::shared_ptr<Kept>> gone;
    std::lock_guard hold(pool().lock);
    auto& all=pool().all;
    const auto idle=std::partition(all.begin(),all.end(),[](const auto& k) { return k->busy; });
    gone.assign(idle,all.end());
    all.erase(idle,all.end());
}

class Wrap final : public IMFTransform {
    std::atomic<ULONG> refs{1};
    std::shared_ptr<Kept> kept;
    IMFTransform* in;
    bool managed{};

    static bool same(IMFMediaType* a, IMFMediaType* b) {
        DWORD how{};
        return a && b && a->IsEqual(b,&how)==S_OK;
    }
    HRESULT check(HRESULT hr) {
        if (FAILED(hr) && hr!=MF_E_TRANSFORM_NEED_MORE_INPUT && hr!=MF_E_TRANSFORM_STREAM_CHANGE &&
            hr!=MF_E_NOTACCEPTING) kept->broken=true;
        return hr;
    }
    ~Wrap() {
        // The next clip must not inherit frames or a fast-forward mode.
        if (FAILED(in->ProcessMessage(MFT_MESSAGE_COMMAND_FLUSH,0))) kept->broken=true;
        ComPtr<IMFQualityAdvise> pace;
        if (SUCCEEDED(kept->decoder.As(&pace))) {
            pace->SetDropMode(MF_DROP_MODE_NONE);
            pace->SetQualityLevel(MF_QUALITY_NORMAL);
        }
        std::lock_guard hold(pool().lock);
        kept->busy=false;
        auto& all=pool().all;
        if (kept->broken || all.size()>SPARE) all.erase(std::remove(all.begin(),all.end(),kept),all.end());
    }
public:
    explicit Wrap(std::shared_ptr<Kept> k) : kept(std::move(k)), in(kept->decoder.Get()) {}
    HRESULT STDMETHODCALLTYPE QueryInterface(REFIID id, void** out) override {
        if (id!=__uuidof(IUnknown) && id!=__uuidof(IMFTransform)) return in->QueryInterface(id,out);
        *out=static_cast<IMFTransform*>(this);
        AddRef();
        return S_OK;
    }
    ULONG STDMETHODCALLTYPE AddRef() override { return ++refs; }
    ULONG STDMETHODCALLTYPE Release() override {
        const auto left=--refs;
        if (!left) delete this;
        return left;
    }
    HRESULT STDMETHODCALLTYPE ProcessMessage(MFT_MESSAGE_TYPE message, ULONG_PTR value) override {
        if (message==MFT_MESSAGE_SET_D3D_MANAGER) {
            managed=true;
            if (value && value==kept->manager) return S_OK;
            const auto hr=in->ProcessMessage(message,value);
            kept->manager=SUCCEEDED(hr) ? value : 0;
            return hr;
        }
        if (message==MFT_MESSAGE_NOTIFY_END_STREAMING) return S_OK;
        if (message==MFT_MESSAGE_NOTIFY_BEGIN_STREAMING) {
            if (kept->streaming) return S_OK;
            kept->streaming=true;
        }
        return in->ProcessMessage(message,value);
    }
    HRESULT STDMETHODCALLTYPE SetInputType(DWORD id, IMFMediaType* type, DWORD flags) override {
        // Someone who gave no graphics device wants frames in memory.
        if (!managed && kept->manager) {
            in->ProcessMessage(MFT_MESSAGE_SET_D3D_MANAGER,0);
            kept->manager=0;
        }
        ComPtr<IMFMediaType> now;
        if (SUCCEEDED(in->GetInputCurrentType(id,&now)) && same(now.Get(),type)) return S_OK;
        return in->SetInputType(id,type,flags);
    }
    HRESULT STDMETHODCALLTYPE SetOutputType(DWORD id, IMFMediaType* type, DWORD flags) override {
        ComPtr<IMFMediaType> now;
        if (SUCCEEDED(in->GetOutputCurrentType(id,&now)) && same(now.Get(),type)) return S_OK;
        return in->SetOutputType(id,type,flags);
    }
    HRESULT STDMETHODCALLTYPE ProcessInput(DWORD id, IMFSample* sample, DWORD flags) override {
        return check(in->ProcessInput(id,sample,flags));
    }
    HRESULT STDMETHODCALLTYPE ProcessOutput(DWORD flags, DWORD count, MFT_OUTPUT_DATA_BUFFER* out, DWORD* status) override {
        return check(in->ProcessOutput(flags,count,out,status));
    }
    HRESULT STDMETHODCALLTYPE GetStreamLimits(DWORD* a, DWORD* b, DWORD* c, DWORD* d) override { return in->GetStreamLimits(a,b,c,d); }
    HRESULT STDMETHODCALLTYPE GetStreamCount(DWORD* a, DWORD* b) override { return in->GetStreamCount(a,b); }
    HRESULT STDMETHODCALLTYPE GetStreamIDs(DWORD a, DWORD* b, DWORD c, DWORD* d) override { return in->GetStreamIDs(a,b,c,d); }
    HRESULT STDMETHODCALLTYPE GetInputStreamInfo(DWORD a, MFT_INPUT_STREAM_INFO* b) override { return in->GetInputStreamInfo(a,b); }
    HRESULT STDMETHODCALLTYPE GetOutputStreamInfo(DWORD a, MFT_OUTPUT_STREAM_INFO* b) override { return in->GetOutputStreamInfo(a,b); }
    HRESULT STDMETHODCALLTYPE GetAttributes(IMFAttributes** a) override { return in->GetAttributes(a); }
    HRESULT STDMETHODCALLTYPE GetInputStreamAttributes(DWORD a, IMFAttributes** b) override { return in->GetInputStreamAttributes(a,b); }
    HRESULT STDMETHODCALLTYPE GetOutputStreamAttributes(DWORD a, IMFAttributes** b) override { return in->GetOutputStreamAttributes(a,b); }
    HRESULT STDMETHODCALLTYPE DeleteInputStream(DWORD a) override { return in->DeleteInputStream(a); }
    HRESULT STDMETHODCALLTYPE AddInputStreams(DWORD a, DWORD* b) override { return in->AddInputStreams(a,b); }
    HRESULT STDMETHODCALLTYPE GetInputAvailableType(DWORD a, DWORD b, IMFMediaType** c) override { return in->GetInputAvailableType(a,b,c); }
    HRESULT STDMETHODCALLTYPE GetOutputAvailableType(DWORD a, DWORD b, IMFMediaType** c) override { return in->GetOutputAvailableType(a,b,c); }
    HRESULT STDMETHODCALLTYPE GetInputCurrentType(DWORD a, IMFMediaType** b) override { return in->GetInputCurrentType(a,b); }
    HRESULT STDMETHODCALLTYPE GetOutputCurrentType(DWORD a, IMFMediaType** b) override { return in->GetOutputCurrentType(a,b); }
    HRESULT STDMETHODCALLTYPE GetInputStatus(DWORD a, DWORD* b) override { return in->GetInputStatus(a,b); }
    HRESULT STDMETHODCALLTYPE GetOutputStatus(DWORD* a) override { return in->GetOutputStatus(a); }
    HRESULT STDMETHODCALLTYPE SetOutputBounds(LONGLONG a, LONGLONG b) override { return in->SetOutputBounds(a,b); }
    HRESULT STDMETHODCALLTYPE ProcessEvent(DWORD a, IMFMediaEvent* b) override { return in->ProcessEvent(a,b); }
};

// Lives as long as the process.
class Factory final : public IClassFactory {
public:
    HRESULT STDMETHODCALLTYPE QueryInterface(REFIID id, void** out) override {
        if (id!=__uuidof(IUnknown) && id!=__uuidof(IClassFactory)) { *out=nullptr; return E_NOINTERFACE; }
        *out=this;
        return S_OK;
    }
    ULONG STDMETHODCALLTYPE AddRef() override { return 2; }
    ULONG STDMETHODCALLTYPE Release() override { return 1; }
    HRESULT STDMETHODCALLTYPE LockServer(BOOL) override { return S_OK; }
    HRESULT STDMETHODCALLTYPE CreateInstance(IUnknown* outer, REFIID id, void** out) override {
        *out=nullptr;
        if (outer) return CLASS_E_NOAGGREGATION;
        std::shared_ptr<Kept> chosen;
        {
            std::lock_guard hold(pool().lock);
            for (auto& k:pool().all) if (!k->busy && !chosen) chosen=k;
            if (chosen) chosen->busy=true;
        }
        if (!chosen) {
            chosen=std::make_shared<Kept>();
            const auto hr=CoCreateInstance(__uuidof(CMSH264DecoderMFT),nullptr,CLSCTX_INPROC_SERVER,
                                           IID_PPV_ARGS(&chosen->decoder));
            if (FAILED(hr)) return hr;
            chosen->busy=true;
            std::lock_guard hold(pool().lock);
            pool().all.push_back(chosen);
        }
        auto* wrap=new(std::nothrow) Wrap(chosen);
        if (!wrap) { chosen->busy=false; return E_OUTOFMEMORY; }
        const auto hr=wrap->QueryInterface(id,out);
        wrap->Release();
        return hr;
    }
};
// Without it, Windows just makes its own decoders as usual.
inline void enlist() {
    static Factory factory;
    const MFT_REGISTER_TYPE_INFO in{MFMediaType_Video,MFVideoFormat_H264}, out{MFMediaType_Video,MFVideoFormat_NV12};
    MFTRegisterLocal(&factory,MFT_CATEGORY_VIDEO_DECODER,L"Vesper kept decoder",MFT_ENUM_FLAG_SYNCMFT,1,&in,1,&out);
}
}
