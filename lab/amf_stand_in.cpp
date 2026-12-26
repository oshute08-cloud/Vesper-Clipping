// A stand-in for AMD's encoder library, to try lab/amd_encoder.h on a PC
// without an AMD card. It is built from AMD's own headers, so it shows whether
// the two sides fit. It says nothing about how a real card behaves. It takes
// pictures and hands out ones that were encoded before: STAND_H264 is a file
// with a delimiter before each picture and one key picture a second.
//
// STAND names faults: late, headless, full, waits, old, refuse, dead, mixed,
// plain (ignores requests for key pictures) or die-<n>.
#pragma warning(push,0)
#include <amf/core/Factory.h>
#include <amf/components/VideoEncoderVCE.h>
#pragma warning(pop)
#include <algorithm>
#include <atomic>
#include <cstdio>
#include <deque>
#include <map>
#include <mutex>
#include <string>
#include <vector>
#include <windows.h>
#pragma comment(lib,"ole32.lib")
using namespace amf;
using Bytes=std::vector<unsigned char>;

static std::string env(const char* name) { char b[600]{}; GetEnvironmentVariableA(name,b,600); return b; }
static bool mode(const char* name) { return env("STAND").find(name)!=std::string::npos; }
static void note(const char* form,...) {
    static std::mutex lock;
    std::lock_guard held(lock);
    FILE* f=nullptr;
    const auto path=env("STAND_LOG");
    if (path.empty() || fopen_s(&f,path.c_str(),"a")) return;
    va_list list; va_start(list,form); vfprintf(f,form,list); va_end(list);
    fclose(f);
}

template<class I, class... More> class Base : public I {
    std::atomic<long> refs{0};
protected:
    std::map<std::wstring,AMFVariant> values;
public:
    virtual ~Base()=default;
    amf_long AMF_STD_CALL Acquire() override { return ++refs; }
    amf_long AMF_STD_CALL Release() override { const auto n=--refs; if (!n) delete this; return n; }
    AMF_RESULT AMF_STD_CALL QueryInterface(const AMFGuid& id, void** out) override {
        if (!(id==I::IID()) && !(id==AMFInterface::IID()) && !((id==More::IID()) || ...)) return AMF_NO_INTERFACE;
        *out=static_cast<I*>(this);
        Acquire();
        return AMF_OK;
    }
    AMF_RESULT AMF_STD_CALL SetProperty(const wchar_t* name, AMFVariantStruct value) override { values[name]=AMFVariant(value); return AMF_OK; }
    AMF_RESULT AMF_STD_CALL GetProperty(const wchar_t* name, AMFVariantStruct* value) const override {
        const auto at=values.find(name);
        if (at==values.end()) return AMF_NOT_FOUND;
        return AMFVariantCopy(value,&at->second);
    }
    amf_bool AMF_STD_CALL HasProperty(const wchar_t* name) const override { return values.contains(name); }
    amf_size AMF_STD_CALL GetPropertyCount() const override { return values.size(); }
    AMF_RESULT AMF_STD_CALL GetPropertyAt(amf_size, wchar_t*, amf_size, AMFVariantStruct*) const override { return AMF_NOT_IMPLEMENTED; }
    AMF_RESULT AMF_STD_CALL Clear() override { values.clear(); return AMF_OK; }
    AMF_RESULT AMF_STD_CALL AddTo(AMFPropertyStorage*, amf_bool, amf_bool) const override { return AMF_NOT_IMPLEMENTED; }
    AMF_RESULT AMF_STD_CALL CopyTo(AMFPropertyStorage*, amf_bool) const override { return AMF_NOT_IMPLEMENTED; }
    void AMF_STD_CALL AddObserver(AMFPropertyStorageObserver*) override {}
    void AMF_STD_CALL RemoveObserver(AMFPropertyStorageObserver*) override {}
    amf_int64 number(const wchar_t* name, amf_int64 usual=0) const {
        const auto at=values.find(name);
        return at==values.end() ? usual : at->second.ToInt64();
    }
};
template<class I, AMF_DATA_TYPE KIND, AMF_MEMORY_TYPE PLACE> class Data : public Base<I,AMFData,AMFPropertyStorage> {
    amf_pts at{}, length{};
public:
    AMF_MEMORY_TYPE AMF_STD_CALL GetMemoryType() override { return PLACE; }
    AMF_RESULT AMF_STD_CALL Duplicate(AMF_MEMORY_TYPE, AMFData**) override { return AMF_NOT_IMPLEMENTED; }
    AMF_RESULT AMF_STD_CALL Convert(AMF_MEMORY_TYPE) override { return AMF_OK; }
    AMF_RESULT AMF_STD_CALL Interop(AMF_MEMORY_TYPE) override { return AMF_OK; }
    AMF_DATA_TYPE AMF_STD_CALL GetDataType() override { return KIND; }
    amf_bool AMF_STD_CALL IsReusable() override { return false; }
    void AMF_STD_CALL SetPts(amf_pts v) override { at=v; }
    amf_pts AMF_STD_CALL GetPts() override { return at; }
    void AMF_STD_CALL SetDuration(amf_pts v) override { length=v; }
    amf_pts AMF_STD_CALL GetDuration() override { return length; }
};
class Buffer final : public Data<AMFBuffer,AMF_DATA_BUFFER,AMF_MEMORY_HOST> {
    Bytes bytes;
public:
    explicit Buffer(Bytes b) : bytes(std::move(b)) {}
    using Base::AddObserver; using Base::RemoveObserver;
    AMF_RESULT AMF_STD_CALL SetSize(amf_size) override { return AMF_NOT_IMPLEMENTED; }
    amf_size AMF_STD_CALL GetSize() override { return bytes.size(); }
    void* AMF_STD_CALL GetNative() override { return bytes.data(); }
    void AMF_STD_CALL AddObserver(AMFBufferObserver*) override {}
    void AMF_STD_CALL RemoveObserver(AMFBufferObserver*) override {}
};
class Surface final : public Data<AMFSurface,AMF_DATA_SURFACE,AMF_MEMORY_DX11> {
public:
    using Base::AddObserver; using Base::RemoveObserver;
    AMF_SURFACE_FORMAT AMF_STD_CALL GetFormat() override { return AMF_SURFACE_NV12; }
    amf_size AMF_STD_CALL GetPlanesCount() override { return 0; }
    AMFPlane* AMF_STD_CALL GetPlaneAt(amf_size) override { return nullptr; }
    AMFPlane* AMF_STD_CALL GetPlane(AMF_PLANE_TYPE) override { return nullptr; }
    AMF_FRAME_TYPE AMF_STD_CALL GetFrameType() override { return AMF_FRAME_PROGRESSIVE; }
    void AMF_STD_CALL SetFrameType(AMF_FRAME_TYPE) override {}
    AMF_RESULT AMF_STD_CALL SetCrop(amf_int32,amf_int32,amf_int32,amf_int32) override { return AMF_OK; }
    AMF_RESULT AMF_STD_CALL CopySurfaceRegion(AMFSurface*,amf_int32,amf_int32,amf_int32,amf_int32,amf_int32,amf_int32) override { return AMF_NOT_IMPLEMENTED; }
    void AMF_STD_CALL AddObserver(AMFSurfaceObserver*) override {}
    void AMF_STD_CALL RemoveObserver(AMFSurfaceObserver*) override {}
};
class Caps final : public Base<AMFCaps,AMFPropertyStorage> {
public:
    Caps() { values[AMF_VIDEO_ENCODER_CAP_QUERY_TIMEOUT_SUPPORT]=AMFVariant(mode("waits")); }
    AMF_ACCELERATION_TYPE AMF_STD_CALL GetAccelerationType() const override { return AMF_ACCEL_HARDWARE; }
    AMF_RESULT AMF_STD_CALL GetInputCaps(AMFIOCaps**) override { return AMF_NOT_IMPLEMENTED; }
    AMF_RESULT AMF_STD_CALL GetOutputCaps(AMFIOCaps**) override { return AMF_NOT_IMPLEMENTED; }
};

struct Film { std::vector<Bytes> pictures; Bytes header; };
static bool is(const Bytes& b, size_t i, int kind) { return !b[i] && !b[i+1] && b[i+2]==1 && (b[i+3]&31)==kind; }
static const Film& film() {
    static const Film whole=[] {
        Film out;
        FILE* f=nullptr;
        if (fopen_s(&f,env("STAND_H264").c_str(),"rb")) return out;
        Bytes all(1<<16);
        size_t have=0;
        while (const size_t n=fread(all.data()+have,1,all.size()-have,f)) { have+=n; if (have==all.size()) all.resize(have*2); }
        fclose(f);
        all.resize(have);
        std::vector<size_t> starts;
        for (size_t i=0;i+3<have;++i) if (is(all,i,9)) starts.push_back(i && !all[i-1] ? i-1 : i);
        starts.push_back(have);
        for (size_t k=0;k+1<starts.size();++k) out.pictures.emplace_back(all.begin()+starts[k],all.begin()+starts[k+1]);
        // Where the picture itself starts, after SPS and PPS.
        if (!out.pictures.empty()) {
            auto& first=out.pictures[0];
            size_t from=0, to=0;
            for (size_t i=0;i+3<first.size();++i) {
                if (!from && is(first,i,7)) from=i;
                if (!to && is(first,i,5)) to=i;
            }
            if (from && to) out.header.assign(first.begin()+from,first.begin()+to);
        }
        return out;
    }();
    return whole;
}
class Encoder final : public Base<AMFComponent,AMFPropertyStorageEx,AMFPropertyStorage> {
    struct One { amf_pts at; bool key; };
    std::mutex lock;
    std::deque<One> inside;
    unsigned taken{}, given{}, place{}, refused{};
    int hz=0;
    bool ready=false, draining=false;
    static inline std::atomic<unsigned> made{0};
    const unsigned mine=++made;
    static bool known(const std::wstring& name) {
        // What an older driver has not heard of.
        return !mode("old") || (name!=AMF_VIDEO_ENCODER_LOWLATENCY_MODE && name!=AMF_VIDEO_ENCODER_OUTPUT_COLOR_PRIMARIES &&
               name!=AMF_VIDEO_ENCODER_MAX_CONSECUTIVE_BPICTURES && name!=AMF_VIDEO_ENCODER_QUERY_TIMEOUT);
    }
public:
    AMF_RESULT AMF_STD_CALL SetProperty(const wchar_t* name, AMFVariantStruct value) override {
        return known(name) ? Base::SetProperty(name,value) : AMF_NOT_FOUND;
    }
    amf_size AMF_STD_CALL GetPropertiesInfoCount() const override { return 0; }
    AMF_RESULT AMF_STD_CALL GetPropertyInfo(amf_size, const AMFPropertyInfo**) const override { return AMF_NOT_FOUND; }
    AMF_RESULT AMF_STD_CALL GetPropertyInfo(const wchar_t*, const AMFPropertyInfo**) const override { return AMF_NOT_FOUND; }
    AMF_RESULT AMF_STD_CALL ValidateProperty(const wchar_t*, AMFVariantStruct, AMFVariantStruct*) const override { return AMF_NOT_FOUND; }
    AMF_RESULT AMF_STD_CALL Init(AMF_SURFACE_FORMAT format, amf_int32 w, amf_int32 h) override {
        if (mode("refuse") || format!=AMF_SURFACE_NV12 || film().pictures.empty()) return AMF_NOT_SUPPORTED;
        hz=int(number(AMF_VIDEO_ENCODER_IDR_PERIOD));
        note("INIT %u %d %d",mine,w,h);
        for (const auto& [name,value] : values)
            if (value.type==AMF_VARIANT_RATE) note(" %ls=%u/%u",name.c_str(),value.rateValue.num,value.rateValue.den);
            else note(" %ls=%lld",name.c_str(),value.ToInt64());
        note("\n");
        if (mode("headless")) {
            AMFInterfacePtr header(new Buffer(film().header));
            values[AMF_VIDEO_ENCODER_EXTRADATA]=AMFVariant(header);
        }
        ready=true;
        return AMF_OK;
    }
    AMF_RESULT AMF_STD_CALL ReInit(amf_int32, amf_int32) override { return AMF_NOT_IMPLEMENTED; }
    AMF_RESULT AMF_STD_CALL Terminate() override {
        std::lock_guard held(lock);
        note("END %u taken %u given %u refused %u\n",mine,taken,given,refused);
        ready=false; inside.clear();
        return AMF_OK;
    }
    AMF_RESULT AMF_STD_CALL Drain() override { std::lock_guard held(lock); draining=true; return AMF_OK; }
    AMF_RESULT AMF_STD_CALL Flush() override { std::lock_guard held(lock); inside.clear(); return AMF_OK; }
    AMF_RESULT AMF_STD_CALL SubmitInput(AMFData* data) override {
        std::lock_guard held(lock);
        if (!ready) return AMF_NOT_INITIALIZED;
        const AMFSurfacePtr surface(data);
        if (!surface) return AMF_INVALID_ARG;
        if (mode("full") && taken%7==3 && refused%4!=3) { ++refused; return AMF_INPUT_FULL; }
        if (mode("full")) ++refused;
        amf_int64 kind=0;
        surface->GetProperty(AMF_VIDEO_ENCODER_FORCE_PICTURE_TYPE,&kind);
        inside.push_back({data->GetPts(),!taken || kind==AMF_VIDEO_ENCODER_PICTURE_TYPE_IDR && !mode("plain") || hz && taken%hz==0});
        ++taken;
        return AMF_OK;
    }
    AMF_RESULT AMF_STD_CALL QueryOutput(AMFData** out) override {
        *out=nullptr;
        if (const auto wait=number(AMF_VIDEO_ENCODER_QUERY_TIMEOUT)) {
            for (int i=0;i<wait;++i) {
                { std::lock_guard held(lock); if (!inside.empty()) break; }
                Sleep(1);
            }
        }
        std::lock_guard held(lock);
        if (!ready) return AMF_NOT_INITIALIZED;
        const auto faults=env("STAND");
        const auto die=faults.find("die-");
        // The trial before is the first encoder, and works.
        if (die!=std::string::npos && mine%2==0 && given>=unsigned(atoi(faults.c_str()+die+4))) return AMF_FAIL;
        const size_t behind=mode("late") && !draining ? 4 : 1;
        if (mode("dead") || inside.size()<behind) return draining && inside.empty() ? AMF_EOF : AMF_REPEAT;
        One one=inside.front();
        inside.pop_front();
        if (mode("mixed") && inside.size()) std::swap(one,inside.front());
        if (one.key) place=0;
        const auto& all=film().pictures;
        Bytes bytes=all[place++%all.size()];
        if (one.key && mode("headless")) {
            // Leave out what the header has.
            const auto& cut=film().header;
            const auto at=std::search(bytes.begin(),bytes.end(),cut.begin(),cut.end());
            if (at!=bytes.end()) bytes.erase(at,at+cut.size());
        }
        AMFData* done=new Buffer(std::move(bytes));
        done->Acquire();
        done->SetPts(one.at);
        *out=done;
        ++given;
        return AMF_OK;
    }
    AMFContext* AMF_STD_CALL GetContext() override { return nullptr; }
    AMF_RESULT AMF_STD_CALL SetOutputDataAllocatorCB(AMFDataAllocatorCB*) override { return AMF_NOT_IMPLEMENTED; }
    AMF_RESULT AMF_STD_CALL GetCaps(AMFCaps** out) override { *out=new Caps; (*out)->Acquire(); return AMF_OK; }
    AMF_RESULT AMF_STD_CALL Optimize(AMFComponentOptimizationCallback*) override { return AMF_NOT_IMPLEMENTED; }
};
class Context final : public Base<AMFContext,AMFPropertyStorage> {
#define NO override { return AMF_NOT_IMPLEMENTED; }
#define NONE override { return nullptr; }
public:
    AMF_RESULT AMF_STD_CALL Terminate() override { return AMF_OK; }
    AMF_RESULT AMF_STD_CALL InitDX9(void*) NO
    void* AMF_STD_CALL GetDX9Device(AMF_DX_VERSION) NONE
    AMF_RESULT AMF_STD_CALL LockDX9() NO
    AMF_RESULT AMF_STD_CALL UnlockDX9() NO
    AMF_RESULT AMF_STD_CALL InitDX11(void* device, AMF_DX_VERSION) override { return device ? AMF_OK : AMF_INVALID_ARG; }
    void* AMF_STD_CALL GetDX11Device(AMF_DX_VERSION) NONE
    AMF_RESULT AMF_STD_CALL LockDX11() NO
    AMF_RESULT AMF_STD_CALL UnlockDX11() NO
    AMF_RESULT AMF_STD_CALL InitOpenCL(void*) NO
    void* AMF_STD_CALL GetOpenCLContext() NONE
    void* AMF_STD_CALL GetOpenCLCommandQueue() NONE
    void* AMF_STD_CALL GetOpenCLDeviceID() NONE
    AMF_RESULT AMF_STD_CALL GetOpenCLComputeFactory(AMFComputeFactory**) NO
    AMF_RESULT AMF_STD_CALL InitOpenCLEx(AMFComputeDevice*) NO
    AMF_RESULT AMF_STD_CALL LockOpenCL() NO
    AMF_RESULT AMF_STD_CALL UnlockOpenCL() NO
    AMF_RESULT AMF_STD_CALL InitOpenGL(amf_handle, amf_handle, amf_handle) NO
    amf_handle AMF_STD_CALL GetOpenGLContext() NONE
    amf_handle AMF_STD_CALL GetOpenGLDrawable() NONE
    AMF_RESULT AMF_STD_CALL LockOpenGL() NO
    AMF_RESULT AMF_STD_CALL UnlockOpenGL() NO
    AMF_RESULT AMF_STD_CALL InitXV(void*) NO
    void* AMF_STD_CALL GetXVDevice() NONE
    AMF_RESULT AMF_STD_CALL LockXV() NO
    AMF_RESULT AMF_STD_CALL UnlockXV() NO
    AMF_RESULT AMF_STD_CALL InitGralloc(void*) NO
    void* AMF_STD_CALL GetGrallocDevice() NONE
    AMF_RESULT AMF_STD_CALL LockGralloc() NO
    AMF_RESULT AMF_STD_CALL UnlockGralloc() NO
    AMF_RESULT AMF_STD_CALL AllocBuffer(AMF_MEMORY_TYPE, amf_size, AMFBuffer**) NO
    AMF_RESULT AMF_STD_CALL AllocSurface(AMF_MEMORY_TYPE, AMF_SURFACE_FORMAT, amf_int32, amf_int32, AMFSurface**) NO
    AMF_RESULT AMF_STD_CALL AllocAudioBuffer(AMF_MEMORY_TYPE, AMF_AUDIO_FORMAT, amf_int32, amf_int32, amf_int32, AMFAudioBuffer**) NO
    AMF_RESULT AMF_STD_CALL CreateBufferFromHostNative(void*, amf_size, AMFBuffer**, AMFBufferObserver*) NO
    AMF_RESULT AMF_STD_CALL CreateSurfaceFromHostNative(AMF_SURFACE_FORMAT, amf_int32, amf_int32, amf_int32, amf_int32, void*, AMFSurface**, AMFSurfaceObserver*) NO
    AMF_RESULT AMF_STD_CALL CreateSurfaceFromDX9Native(void*, AMFSurface**, AMFSurfaceObserver*) NO
    AMF_RESULT AMF_STD_CALL CreateSurfaceFromDX11Native(void* texture, AMFSurface** out, AMFSurfaceObserver*) override {
        if (!texture) return AMF_INVALID_ARG;
        *out=new Surface;
        (*out)->Acquire();
        return AMF_OK;
    }
    AMF_RESULT AMF_STD_CALL CreateSurfaceFromOpenGLNative(AMF_SURFACE_FORMAT, amf_handle, AMFSurface**, AMFSurfaceObserver*) NO
    AMF_RESULT AMF_STD_CALL CreateSurfaceFromGrallocNative(amf_handle, AMFSurface**, AMFSurfaceObserver*) NO
    AMF_RESULT AMF_STD_CALL CreateSurfaceFromOpenCLNative(AMF_SURFACE_FORMAT, amf_int32, amf_int32, void**, AMFSurface**, AMFSurfaceObserver*) NO
    AMF_RESULT AMF_STD_CALL CreateBufferFromOpenCLNative(void*, amf_size, AMFBuffer**) NO
    AMF_RESULT AMF_STD_CALL GetCompute(AMF_MEMORY_TYPE, AMFCompute**) NO
};
class Factory final : public AMFFactory {
public:
    AMF_RESULT AMF_STD_CALL CreateContext(AMFContext** out) override { *out=new Context; (*out)->Acquire(); return AMF_OK; }
    AMF_RESULT AMF_STD_CALL CreateComponent(AMFContext*, const wchar_t* id, AMFComponent** out) override {
        if (wcscmp(id,AMFVideoEncoderVCE_AVC)) return AMF_NOT_SUPPORTED;
        *out=new Encoder;
        (*out)->Acquire();
        return AMF_OK;
    }
    AMF_RESULT AMF_STD_CALL SetCacheFolder(const wchar_t*) NO
    const wchar_t* AMF_STD_CALL GetCacheFolder() NONE
    AMF_RESULT AMF_STD_CALL GetDebug(AMFDebug**) NO
    AMF_RESULT AMF_STD_CALL GetTrace(AMFTrace**) NO
    AMF_RESULT AMF_STD_CALL GetPrograms(AMFPrograms**) NO
};
static amf_uint64 version() { return mode("old") ? AMF_MAKE_FULL_VERSION(1,4,24,0) : AMF_FULL_VERSION; }
extern "C" __declspec(dllexport) AMF_RESULT AMF_CDECL_CALL AMFQueryVersion(amf_uint64* out) { *out=version(); return AMF_OK; }
extern "C" __declspec(dllexport) AMF_RESULT AMF_CDECL_CALL AMFInit(amf_uint64 wanted, AMFFactory** out) {
    static Factory one;
    if (wanted>version()) return AMF_NOT_SUPPORTED;
    *out=&one;
    return AMF_OK;
}
