#pragma once
#include <d3d10_1.h>
#include <mutex>
#include <string>
#include <thread>
#include "encoder.h"
#pragma warning(push,0)
#include <amf/core/Factory.h>
#include <amf/components/VideoEncoderVCE.h>
#pragma warning(pop)
#pragma comment(lib,"ole32.lib")

// AMD's own encoder library, which comes with its driver. Windows reaches the
// same part of the card, but knows only a few of its options. Only for rolling
// capture. A few pictures are encoded first: where that fails, `open` throws
// and the caller goes on with Windows' way.
class AmdEncoder final : public Encoder {
    struct Slot {
        winrt::com_ptr<ID3D11Texture2D> source, own;
        Tick slot{}, submit{};
    };
    struct Packet { std::vector<BYTE> data; amf_pts time; Tick ready; };
    HMODULE driver{};
    amf::AMFFactory* factory{};
    amf::AMFContextPtr context;
    amf::AMFComponentPtr codec;
    winrt::com_ptr<ID3D11DeviceContext> pictures;
    std::array<Slot,8> ring;
    std::vector<BYTE> header;  // SPS and PPS, for drivers which leave them out.
    replay::Pipe* sink{};
    amf_uint64 runtime{};
    unsigned count{}, hz=120, mbps=40, level=1, wide=1920, high=1080;
    unsigned submitted{}, completed{}, peak{}, starved{}, full{}, headers{}, unknown{};
    winrt::handle signal, work;
    std::thread waiter;
    std::mutex lock;
    std::deque<Packet> made;
    std::string problem;  // Set by the waiter, thrown by the owner.
    std::atomic<unsigned> outstanding{0};
    std::atomic<bool> stopping{false};
    bool patient=false;   // The driver waits for a picture by itself.

    static void check(AMF_RESULT state, const char* what) {
        if (state!=AMF_OK) throw std::runtime_error(std::string("AMF ")+what+" "+std::to_string(int(state)));
    }
    static bool holds(const std::vector<BYTE>& data, int kind) {
        for (size_t i=0;i+3<data.size();++i)
            if (!data[i] && !data[i+1] && data[i+2]==1 && (data[i+3]&31)==kind) return true;
        return false;
    }
    static int setting(const wchar_t* name, int usual, std::initializer_list<int> allowed) {
        wchar_t raw[8];
        const DWORD n=GetEnvironmentVariableW(name,raw,8);
        const int value=n && n<8 ? _wtoi(raw) : usual;
        return std::find(allowed.begin(),allowed.end(),value)!=allowed.end() ? value : usual;
    }
    // Cards and drivers know different options. One that is missing is fine.
    template<class T> void wish(const wchar_t* name, const T& value) {
        if (codec->SetProperty(name,value)!=AMF_OK) ++unknown;
    }
    template<class T> void need(const wchar_t* name, const T& value, const char* what) {
        check(codec->SetProperty(name,value),what);
    }
    static Tick frequency() { LARGE_INTEGER f; QueryPerformanceFrequency(&f); return f.QuadPart; }
    amf_pts time(Tick slot) const { return (slot*10000000+hz/2)/hz; }

    void make() {
        codec=nullptr;
        check(factory->CreateComponent(context,AMFVideoEncoderVCE_AVC,&codec),"has no H.264 encoder");
        // The first one resets all others.
        need(AMF_VIDEO_ENCODER_USAGE,amf_int64(AMF_VIDEO_ENCODER_USAGE_TRANSCODING),"usage");
        wish(AMF_VIDEO_ENCODER_QUALITY_PRESET,amf_int64(level==1 ? AMF_VIDEO_ENCODER_QUALITY_PRESET_SPEED :
             level==3 ? AMF_VIDEO_ENCODER_QUALITY_PRESET_BALANCED : AMF_VIDEO_ENCODER_QUALITY_PRESET_QUALITY));
        need(AMF_VIDEO_ENCODER_PROFILE,amf_int64(AMF_VIDEO_ENCODER_PROFILE_HIGH),"profile");
        const UINT64 blocks=UINT64((wide+15)/16)*((high+15)/16)*hz;
        wish(AMF_VIDEO_ENCODER_PROFILE_LEVEL,amf_int64(blocks<=983040 ? AMF_H264_LEVEL__5_1 : blocks<=2073600 ?
             AMF_H264_LEVEL__5_2 : blocks<=4177920 ? AMF_H264_LEVEL__6 : AMF_H264_LEVEL__6_1));
        need(AMF_VIDEO_ENCODER_FRAMERATE,AMFConstructRate(hz,1),"rate");
        // Pictures come out in the order they went in.
        wish(AMF_VIDEO_ENCODER_MAX_CONSECUTIVE_BPICTURES,amf_int64(0));
        wish(AMF_VIDEO_ENCODER_B_PIC_PATTERN,amf_int64(0));
        wish(AMF_VIDEO_ENCODER_LOWLATENCY_MODE,true);
        // The chosen bitrate is a ceiling, as with NVENC, and replay memory
        // relies on it. Quiet scenes stop at a quality instead of filling it.
        // That is a lowest quantiser here, which every card knows.
        const amf_int64 most=amf_int64(mbps)*1000000;
        const int target=setting(L"VESPER_QUALITY",20,{0,17,20,24});
        need(AMF_VIDEO_ENCODER_RATE_CONTROL_METHOD,amf_int64(target ?
             AMF_VIDEO_ENCODER_RATE_CONTROL_METHOD_PEAK_CONSTRAINED_VBR : AMF_VIDEO_ENCODER_RATE_CONTROL_METHOD_CBR),"rate control");
        need(AMF_VIDEO_ENCODER_TARGET_BITRATE,most,"bitrate");
        need(AMF_VIDEO_ENCODER_PEAK_BITRATE,most,"bitrate");
        wish(AMF_VIDEO_ENCODER_VBV_BUFFER_SIZE,most);
        wish(AMF_VIDEO_ENCODER_MIN_QP,amf_int64(target ? target : 0));
        wish(AMF_VIDEO_ENCODER_MAX_QP,amf_int64(51));
        wish(AMF_VIDEO_ENCODER_RATE_CONTROL_SKIP_FRAME_ENABLE,false);
        wish(AMF_VIDEO_ENCODER_FILLER_DATA_ENABLE,false);
        wish(AMF_VIDEO_ENCODER_PREENCODE_ENABLE,amf_int64(AMF_VIDEO_ENCODER_PREENCODE_DISABLED));
        wish(AMF_VIDEO_ENCODER_ENABLE_VBAQ,setting(L"VESPER_ADAPTIVE",0,{0,1})==1);
        wish(AMF_VIDEO_ENCODER_DE_BLOCKING_FILTER,true);
        // Clips start on whole seconds. Each of those is asked for as well.
        need(AMF_VIDEO_ENCODER_IDR_PERIOD,amf_int64(hz),"key pictures");
        wish(AMF_VIDEO_ENCODER_HEADER_INSERTION_SPACING,amf_int64(0));
        wish(AMF_VIDEO_ENCODER_OUTPUT_FULL_RANGE_COLOR,false);
        wish(AMF_VIDEO_ENCODER_OUTPUT_COLOR_PROFILE,amf_int64(AMF_VIDEO_CONVERTER_COLOR_PROFILE_709));
        wish(AMF_VIDEO_ENCODER_OUTPUT_TRANSFER_CHARACTERISTIC,amf_int64(AMF_COLOR_TRANSFER_CHARACTERISTIC_BT709));
        wish(AMF_VIDEO_ENCODER_OUTPUT_COLOR_PRIMARIES,amf_int64(AMF_COLOR_PRIMARIES_BT709));
        amf::AMFCapsPtr caps;
        bool waits=false;
        patient=codec->GetCaps(&caps)==AMF_OK && caps && caps->GetProperty(AMF_VIDEO_ENCODER_CAP_QUERY_TIMEOUT_SUPPORT,&waits)==AMF_OK &&
                waits && codec->SetProperty(AMF_VIDEO_ENCODER_QUERY_TIMEOUT,amf_int64(50))==AMF_OK;
        check(codec->Init(amf::AMF_SURFACE_NV12,int(wide),int(high)),"start");
        amf::AMFVariant extra;
        if (codec->GetProperty(AMF_VIDEO_ENCODER_EXTRADATA,&extra)==AMF_OK && extra.type==amf::AMF_VARIANT_INTERFACE && extra.pInterface) {
            const amf::AMFBufferPtr bytes(extra.pInterface);
            if (bytes) {
                const auto* data=static_cast<const BYTE*>(bytes->GetNative());
                header.assign(data,data+bytes->GetSize());
            }
        }
    }
    AMF_RESULT submit(Slot& s) {
        amf::AMFSurfacePtr surface;
        check(context->CreateSurfaceFromDX11Native(s.own.get(),&surface,nullptr),"picture");
        surface->SetPts(time(s.slot));
        surface->SetDuration(time(s.slot+1)-time(s.slot));
        if (s.slot%hz==0) {
            surface->SetProperty(AMF_VIDEO_ENCODER_FORCE_PICTURE_TYPE,amf_int64(AMF_VIDEO_ENCODER_PICTURE_TYPE_IDR));
            surface->SetProperty(AMF_VIDEO_ENCODER_INSERT_SPS,true);
            surface->SetProperty(AMF_VIDEO_ENCODER_INSERT_PPS,true);
        }
        // It can take a moment until there is room.
        for (int tries=0;;++tries) {
            const auto state=codec->SubmitInput(surface);
            if (state!=AMF_INPUT_FULL || tries>=250) return state==AMF_NEED_MORE_INPUT ? AMF_OK : state;
            ++full;
            Sleep(1);
        }
    }
    // True once a picture came out. False when there is none yet.
    bool take(Packet& p) {
        amf::AMFDataPtr data;
        const auto state=codec->QueryOutput(&data);
        if (!data) {
            if (state!=AMF_OK && state!=AMF_REPEAT && state!=AMF_NEED_MORE_INPUT && state!=AMF_EOF) check(state,"output");
            return false;
        }
        const amf::AMFBufferPtr bytes(data);
        if (!bytes || !bytes->GetNative() || !bytes->GetSize()) throw std::runtime_error("AMF output is empty");
        const auto* from=static_cast<const BYTE*>(bytes->GetNative());
        p={std::vector<BYTE>(from,from+bytes->GetSize()),data->GetPts(),now()};
        return true;
    }
    // Nothing is kept of these. The real encoder starts afresh.
    void rehearse() {
        constexpr unsigned trial=4;
        for (unsigned i=0;i<trial;++i) {
            ring[i].slot=i;
            check(submit(ring[i]),"input");
        }
        codec->Drain();
        const Tick until=now()+2*frequency();
        Packet p;
        for (unsigned got=0;got<trial;) {
            if (take(p)) {
                if (std::abs(p.time-time(got))>5000000/hz) throw std::runtime_error("AMF changes the order of pictures");
                if (!got && (!holds(p.data,5) || !(holds(p.data,7) && holds(p.data,8)) && !(holds(header,7) && holds(header,8))))
                    throw std::runtime_error("AMF started without a key picture");
                ++got;
            } else if (now()>until) throw std::runtime_error("AMF gave no pictures");
            else if (!patient) Sleep(1);
        }
        check(codec->Terminate(),"trial");
    }
    void fail(const char* what) {
        { std::lock_guard held(lock); if (problem.empty()) problem=what; }
        SetEvent(signal.get());
    }
    void observe() noexcept {
        while (!stopping) {
            if (!outstanding.load()) { WaitForSingleObject(work.get(),200); continue; }
            try {
                Packet p;
                if (!take(p)) { if (!patient) Sleep(1); continue; }
                { std::lock_guard held(lock); made.push_back(std::move(p)); }
                --outstanding;
                SetEvent(signal.get());
            } catch (const std::exception& e) { return fail(e.what()); }
        }
    }
    void drain() {
        const Tick began=now(), limit=3*frequency();
        while (completed<submitted) {
            collect();
            if (completed<submitted && now()-began>limit) throw std::runtime_error("AMF drain timeout");
            if (completed<submitted) WaitForSingleObject(signal.get(),50);
        }
    }
    void connect(ID3D11Device* device) {
#ifdef VESPER_AMF_STAND_IN
        // A test program with its own library beside it. See lab/amf_stand_in.cpp.
        driver=LoadLibraryExW(AMF_DLL_NAME,nullptr,LOAD_LIBRARY_SEARCH_APPLICATION_DIR);
#else
        if (maker(device)!=0x1002) throw std::runtime_error("Not an AMD card");
        driver=LoadLibraryExW(AMF_DLL_NAME,nullptr,LOAD_LIBRARY_SEARCH_SYSTEM32);
#endif
        if (!driver) throw std::runtime_error("AMF is not installed");
        const auto version=reinterpret_cast<AMFQueryVersion_Fn>(GetProcAddress(driver,AMF_QUERY_VERSION_FUNCTION_NAME));
        const auto start=reinterpret_cast<AMFInit_Fn>(GetProcAddress(driver,AMF_INIT_FUNCTION_NAME));
        if (!version || !start) throw std::runtime_error("AMF entry points unavailable");
        check(version(&runtime),"version");
        // An older driver has all that is used here.
        if (start(AMF_FULL_VERSION,&factory)!=AMF_OK) check(start(std::min<amf_uint64>(runtime,AMF_FULL_VERSION),&factory),"library");
        check(factory->CreateContext(&context),"context");
        device->GetImmediateContext(pictures.put());
        // The encoder uses the device from its own threads.
        pictures.as<ID3D10Multithread>()->SetMultithreadProtected(TRUE);
        check(context->InitDX11(device),"device");
        signal.attach(CreateEventW(nullptr,FALSE,FALSE,nullptr));
        work.attach(CreateEventW(nullptr,FALSE,FALSE,nullptr));
        if (!signal || !work) winrt::throw_last_error();
    }
    // Pictures are written by a compute shader. The driver gets a kind of
    // texture that every version of it is known to read.
    static winrt::com_ptr<ID3D11Texture2D> texture(ID3D11Device* device, D3D11_TEXTURE2D_DESC d) {
        winrt::com_ptr<ID3D11Texture2D> made;
        d.BindFlags=D3D11_BIND_RENDER_TARGET|D3D11_BIND_SHADER_RESOURCE;
        d.MiscFlags=0;
        winrt::check_hresult(device->CreateTexture2D(&d,nullptr,made.put()));
        return made;
    }
public:
    // Who made the card behind this device.
    static UINT maker(ID3D11Device* device) {
        winrt::com_ptr<IDXGIDevice> own;
        winrt::com_ptr<IDXGIAdapter> adapter;
        DXGI_ADAPTER_DESC desc{};
        winrt::check_hresult(device->QueryInterface(own.put()));
        winrt::check_hresult(own->GetAdapter(adapter.put()));
        winrt::check_hresult(adapter->GetDesc(&desc));
        return desc.VendorId;
    }
    // Encode a few pictures and say which version did it. For the PC check.
    std::string probe(ID3D11Device* device) {
        count=4;
        connect(device);
        D3D11_TEXTURE2D_DESC d{wide,high,1,1,DXGI_FORMAT_NV12,{1,0},D3D11_USAGE_DEFAULT,0,0,0};
        for (unsigned i=0;i<count;++i) ring[i].own=texture(device,d);
        make();
        rehearse();
        return std::to_string(AMF_GET_MAJOR_VERSION(runtime))+"."+std::to_string(AMF_GET_MINOR_VERSION(runtime))+"."+
               std::to_string(AMF_GET_SUBMINOR_VERSION(runtime));
    }
    void open(ID3D11Device* device, Conversion& gpu, unsigned slots, unsigned effort, int, unsigned,
              const std::filesystem::path&, replay::Pipe* output, unsigned bitrate) override {
        if (!output) throw std::runtime_error("AMF needs a rolling capture");
        sink=output; hz=output->rate; count=slots; level=effort; mbps=bitrate;
        connect(device);
        for (unsigned i=0;i<count;++i) {
            auto& s=ring[i];
            s.source.copy_from(gpu.convertedTexture(i));
            D3D11_TEXTURE2D_DESC d{};
            s.source->GetDesc(&d);
            if (d.Format!=DXGI_FORMAT_NV12) throw std::runtime_error("Requested input unavailable");
            wide=d.Width; high=d.Height;
            s.own=texture(device,d);
        }
        make();
        rehearse();
        unknown=full=0;
        make();
        waiter=std::thread(&AmdEncoder::observe,this);
    }
    HANDLE event() const override { return signal.get(); }
    void collect() override {
        for (;;) {
            Packet p;
            {
                std::lock_guard held(lock);
                if (!problem.empty()) throw std::runtime_error(problem);
                if (made.empty()) break;
                p=std::move(made.front());
                made.pop_front();
            }
            if (completed==submitted) throw std::runtime_error("AMF gave a picture too many");
            auto& s=ring[completed%count];
            if (std::abs(p.time-time(s.slot))>5000000/hz) throw std::runtime_error("AMF changed the order of pictures");
            if (holds(p.data,5) && !holds(p.data,7)) {
                p.data.insert(p.data.begin(),header.begin(),header.end());
                ++headers;
            }
            ++completed;
            // Whoever reads this knows by its first word to go on without AMF.
            try { sink->append(0,s.slot,p.data.data(),p.data.size(),p.ready); }
            catch (const std::exception& e) { throw std::runtime_error(std::string("AMF pictures: ")+e.what()); }
        }
        if (completed<submitted && now()-ring[completed%count].submit>5*frequency()/2)
            throw std::runtime_error("AMF completion timeout");
    }
    bool available() override {
        collect();
        if (submitted-completed<count) return true;
        ++starved;
        return false;
    }
    unsigned index() const override { return submitted%count; }
    bool marked(Tick slot) const override { return sink->marked(slot); }
    void encode(Tick slot) override {
        auto& s=ring[index()];
        pictures->CopyResource(s.own.get(),s.source.get());
        s.slot=slot;
        s.submit=now();
        check(submit(s),"input");
        ++submitted;
        ++outstanding;
        SetEvent(work.get());
        peak=std::max(peak,submitted-completed);
    }
    void finish(const std::filesystem::path&) override {
        codec->Drain();
        drain();
    }
    void report() const override {
        printf("\"encoder\":{\"name\":\"AMD AMF %u.%u.%u\",\"pool\":%u,\"peak\":%u,\"starved\":%u,\"busy\":%u,\"delayed\":0,"
               "\"packets\":%u,\"added_headers\":%u,\"unknown_options\":%u,\"waits\":%u},",
               unsigned(AMF_GET_MAJOR_VERSION(runtime)),unsigned(AMF_GET_MINOR_VERSION(runtime)),unsigned(AMF_GET_SUBMINOR_VERSION(runtime)),
               count,peak,starved,full,completed,headers,unknown,unsigned(patient));
    }
    unsigned close() noexcept override {
        unsigned failures=0;
        stopping=true;
        if (work) SetEvent(work.get());
        if (waiter.joinable()) waiter.join();
        if (codec) failures+=codec->Terminate()!=AMF_OK;
        codec=nullptr;
        if (context) failures+=context->Terminate()!=AMF_OK;
        context=nullptr;
        factory=nullptr;
        for (auto& s : ring) s={};
        pictures=nullptr;
        if (driver && !FreeLibrary(std::exchange(driver,nullptr))) ++failures;
        return failures;
    }
    ~AmdEncoder() override { close(); }
};
