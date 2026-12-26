#pragma once
#include <mfapi.h>
#include <mfidl.h>
#include <mferror.h>
#include <mftransform.h>
#include <strmif.h>
#include <codecapi.h>
#include <d3d10_1.h>
#include <mutex>
#include <string>
#include <thread>
#include "encoder.h"
#pragma comment(lib,"mfplat.lib")
#pragma comment(lib,"mfuuid.lib")
#pragma comment(lib,"strmiids.lib")
#pragma comment(lib,"ole32.lib")

// The graphics card's own encoder through Windows, for cards without NVENC.
// AMD, Intel and NVIDIA drivers all offer it. Only for rolling capture.
// The encoder calls back on a thread of its own: it says when it can take a
// picture and hands over finished ones. The capture thread does the rest.
class WindowsEncoder final : public Encoder {
    struct Slot {
        winrt::com_ptr<ID3D11Texture2D> source, own;
        winrt::com_ptr<IMFMediaBuffer> buffer;
        Tick slot{}, submit{};
    };
    struct Packet { std::vector<BYTE> data; LONGLONG time; Tick ready; };
    winrt::com_ptr<ID3D11DeviceContext> context;
    winrt::com_ptr<IMFDXGIDeviceManager> manager;
    winrt::com_ptr<IMFActivate> found;
    winrt::com_ptr<IMFTransform> codec;
    winrt::com_ptr<IMFMediaEventGenerator> events;
    winrt::com_ptr<ICodecAPI> options;
    std::array<Slot,8> ring;
    std::wstring name;
    std::vector<BYTE> header;  // SPS and PPS, for drivers which send them once.
    replay::Pipe* sink{};
    unsigned count{}, hz=120, submitted{}, completed{}, peak{}, starved{}, forced{}, headers{};
    winrt::handle signal, drained;
    std::thread waiter;
    std::mutex lock;
    std::deque<Packet> made;
    std::string problem;  // Set by the waiter, thrown by the owner.
    std::atomic<unsigned> wanted{0};
    bool started=false;

    static bool holds(const std::vector<BYTE>& data, int kind) {
        for (size_t i=0;i+3<data.size();++i)
            if (!data[i] && !data[i+1] && data[i+2]==1 && (data[i+3]&31)==kind) return true;
        return false;
    }
    // Drivers know different options. One that is missing is not an error.
    bool set(const GUID& option, ULONG value, VARTYPE type=VT_UI4) {
        VARIANT v{};
        v.vt=type;
        if (type==VT_BOOL) v.boolVal=value ? VARIANT_TRUE : VARIANT_FALSE; else v.ulVal=value;
        return options && options->IsSupported(&option)==S_OK && SUCCEEDED(options->SetValue(&option,&v));
    }
    void fail(const char* what) {
        { std::lock_guard held(lock); if (problem.empty()) problem=what; }
        SetEvent(signal.get());
        SetEvent(drained.get());
    }
    void readHeader() {
        winrt::com_ptr<IMFMediaType> type;
        UINT32 size{};
        if (FAILED(codec->GetOutputCurrentType(0,type.put())) ||
            FAILED(type->GetBlobSize(MF_MT_MPEG_SEQUENCE_HEADER,&size)) || !size) return;
        std::vector<BYTE> blob(size);
        if (FAILED(type->GetBlob(MF_MT_MPEG_SEQUENCE_HEADER,blob.data(),size,nullptr)) || !holds(blob,7) || !holds(blob,8)) return;
        std::lock_guard held(lock);
        header=std::move(blob);
    }
    void take() {
        MFT_OUTPUT_STREAM_INFO about{};
        winrt::check_hresult(codec->GetOutputStreamInfo(0,&about));
        MFT_OUTPUT_DATA_BUFFER out{};
        winrt::com_ptr<IMFSample> sample;
        if (!(about.dwFlags&(MFT_OUTPUT_STREAM_PROVIDES_SAMPLES|MFT_OUTPUT_STREAM_CAN_PROVIDE_SAMPLES))) {
            winrt::com_ptr<IMFMediaBuffer> room;
            winrt::check_hresult(MFCreateSample(sample.put()));
            winrt::check_hresult(MFCreateMemoryBuffer(std::max<DWORD>(about.cbSize,1<<22),room.put()));
            winrt::check_hresult(sample->AddBuffer(room.get()));
            out.pSample=sample.get();
        }
        DWORD state{};
        const HRESULT hr=codec->ProcessOutput(0,1,&out,&state);
        if (out.pEvents) out.pEvents->Release();
        if (hr==MF_E_TRANSFORM_STREAM_CHANGE) {
            // The same picture comes again in an event of its own.
            winrt::com_ptr<IMFMediaType> type;
            winrt::check_hresult(codec->GetOutputAvailableType(0,0,type.put()));
            winrt::check_hresult(codec->SetOutputType(0,type.get(),0));
            readHeader();
            return;
        }
        winrt::check_hresult(hr);
        if (!sample) sample.attach(out.pSample);
        Packet p{{},0,now()};
        winrt::com_ptr<IMFMediaBuffer> bytes;
        BYTE* data{};
        DWORD size{};
        winrt::check_hresult(sample->GetSampleTime(&p.time));
        winrt::check_hresult(sample->ConvertToContiguousBuffer(bytes.put()));
        winrt::check_hresult(bytes->Lock(&data,nullptr,&size));
        p.data.assign(data,data+size);
        bytes->Unlock();
        { std::lock_guard held(lock); made.push_back(std::move(p)); }
        SetEvent(signal.get());
    }
    void observe() noexcept {
        for (;;) {
            winrt::com_ptr<IMFMediaEvent> event;
            MediaEventType type{};
            HRESULT state{};
            if (FAILED(events->GetEvent(0,event.put()))) return;
            if (FAILED(event->GetType(&type)) || FAILED(event->GetStatus(&state)) || FAILED(state)) return fail("Encoder event failed");
            try {
                if (type==METransformNeedInput) { ++wanted; SetEvent(signal.get()); }
                else if (type==METransformHaveOutput) take();
                else if (type==METransformDrainComplete) SetEvent(drained.get());
                else if (type==MEError) return fail("Encoder failed");
            } catch (const winrt::hresult_error&) { return fail("Encoder output failed"); }
        }
    }
    void choose(ID3D11Device* device) {
        winrt::com_ptr<IDXGIAdapter> adapter;
        winrt::com_ptr<IDXGIDevice> own;
        winrt::check_hresult(device->QueryInterface(own.put()));
        winrt::check_hresult(own->GetAdapter(adapter.put()));
        DXGI_ADAPTER_DESC desc{};
        winrt::check_hresult(adapter->GetDesc(&desc));
        // Another card's encoder could not read these pictures.
        winrt::com_ptr<IMFAttributes> only;
        winrt::check_hresult(MFCreateAttributes(only.put(),1));
        winrt::check_hresult(only->SetBlob(MFT_ENUM_ADAPTER_LUID,reinterpret_cast<const UINT8*>(&desc.AdapterLuid),sizeof(LUID)));
        const MFT_REGISTER_TYPE_INFO in{MFMediaType_Video,MFVideoFormat_NV12}, out{MFMediaType_Video,MFVideoFormat_H264};
        IMFActivate** list{};
        UINT32 n{};
        winrt::check_hresult(MFTEnum2(MFT_CATEGORY_VIDEO_ENCODER,MFT_ENUM_FLAG_HARDWARE|MFT_ENUM_FLAG_SORTANDFILTER,&in,&out,only.get(),&list,&n));
        for (UINT32 i=0;i<n;++i) {
            if (!codec && SUCCEEDED(list[i]->ActivateObject(IID_PPV_ARGS(codec.put())))) {
                wchar_t text[128]{};
                list[i]->GetString(MFT_FRIENDLY_NAME_Attribute,text,128,nullptr);
                name=text;
                found.copy_from(list[i]);
            }
            list[i]->Release();
        }
        CoTaskMemFree(list);
        if (!codec) throw std::runtime_error("This graphics card has no H.264 encoder");
    }
    void drain() {
        const Tick began=now(), limit=3*frequency();
        while (completed<submitted) {
            collect();
            if (completed<submitted && now()-began>limit) throw std::runtime_error("Encoder drain timeout");
            if (completed<submitted) WaitForSingleObject(signal.get(),50);
        }
    }
    static Tick frequency() { LARGE_INTEGER f; QueryPerformanceFrequency(&f); return f.QuadPart; }
    LONGLONG time(Tick slot) const { return (slot*10000000+hz/2)/hz; }
public:
    void open(ID3D11Device* device, Conversion& gpu, unsigned slots, unsigned level, int, unsigned,
              const std::filesystem::path&, replay::Pipe* output, unsigned bitrate) override {
        if (!output) throw std::runtime_error("The Windows encoder needs a rolling capture");
        sink=output; hz=output->rate; count=slots;
        winrt::check_hresult(MFStartup(MF_VERSION));
        started=true;
        signal.attach(CreateEventW(nullptr,FALSE,FALSE,nullptr));
        drained.attach(CreateEventW(nullptr,FALSE,FALSE,nullptr));
        if (!signal || !drained) winrt::throw_last_error();
        device->GetImmediateContext(context.put());
        // The encoder uses the device from its own threads.
        context.as<ID3D10Multithread>()->SetMultithreadProtected(TRUE);
        choose(device);
        winrt::com_ptr<IMFAttributes> traits;
        winrt::check_hresult(codec->GetAttributes(traits.put()));
        UINT32 async{};
        traits->GetUINT32(MF_TRANSFORM_ASYNC,&async);
        if (!async) throw std::runtime_error("Unexpected encoder");
        winrt::check_hresult(traits->SetUINT32(MF_TRANSFORM_ASYNC_UNLOCK,TRUE));
        traits->SetUINT32(MF_LOW_LATENCY,TRUE);
        UINT token{};
        winrt::check_hresult(MFCreateDXGIDeviceManager(&token,manager.put()));
        winrt::check_hresult(manager->ResetDevice(device,token));
        winrt::check_hresult(codec->ProcessMessage(MFT_MESSAGE_SET_D3D_MANAGER,reinterpret_cast<ULONG_PTR>(manager.get())));
        options=codec.try_as<ICodecAPI>();
        D3D11_TEXTURE2D_DESC picture{};
        gpu.convertedTexture(0)->GetDesc(&picture);
        const auto describe=[&](const GUID& format) {
            winrt::com_ptr<IMFMediaType> type;
            winrt::check_hresult(MFCreateMediaType(type.put()));
            winrt::check_hresult(type->SetGUID(MF_MT_MAJOR_TYPE,MFMediaType_Video));
            winrt::check_hresult(type->SetGUID(MF_MT_SUBTYPE,format));
            winrt::check_hresult(MFSetAttributeSize(type.get(),MF_MT_FRAME_SIZE,picture.Width,picture.Height));
            winrt::check_hresult(MFSetAttributeRatio(type.get(),MF_MT_FRAME_RATE,hz,1));
            winrt::check_hresult(MFSetAttributeRatio(type.get(),MF_MT_PIXEL_ASPECT_RATIO,1,1));
            type->SetUINT32(MF_MT_INTERLACE_MODE,MFVideoInterlace_Progressive);
            type->SetUINT32(MF_MT_VIDEO_NOMINAL_RANGE,MFNominalRange_16_235);
            type->SetUINT32(MF_MT_VIDEO_PRIMARIES,MFVideoPrimaries_BT709);
            type->SetUINT32(MF_MT_TRANSFER_FUNCTION,MFVideoTransFunc_709);
            type->SetUINT32(MF_MT_YUV_MATRIX,MFVideoTransferMatrix_BT709);
            return type;
        };
        // The chosen bitrate is a ceiling, as with NVENC. Quiet scenes need less.
        const ULONG most=bitrate*1000000, usual=most/10*7;
        set(CODECAPI_AVEncCommonRateControlMode,eAVEncCommonRateControlMode_PeakConstrainedVBR);
        const auto out=describe(MFVideoFormat_H264);
        winrt::check_hresult(out->SetUINT32(MF_MT_AVG_BITRATE,usual));
        out->SetUINT32(MF_MT_MPEG2_PROFILE,eAVEncH264VProfile_High);
        const UINT64 blocks=UINT64((picture.Width+15)/16)*((picture.Height+15)/16)*hz;
        // Beyond this Windows has no name for it, and the encoder decides.
        if (blocks<=2073600)
            out->SetUINT32(MF_MT_MPEG2_LEVEL,blocks>983040 ? eAVEncH264VLevel5_2 : eAVEncH264VLevel5_1);
        winrt::check_hresult(codec->SetOutputType(0,out.get(),0));
        winrt::check_hresult(codec->SetInputType(0,describe(MFVideoFormat_NV12).get(),0));
        set(CODECAPI_AVEncCommonMeanBitRate,usual);
        set(CODECAPI_AVEncCommonMaxBitRate,most);
        set(CODECAPI_AVEncMPVGOPSize,hz);
        set(CODECAPI_AVEncMPVDefaultBPictureCount,0);
        set(CODECAPI_AVLowLatencyMode,TRUE,VT_BOOL);
        set(CODECAPI_AVEncCommonQualityVsSpeed,level==1 ? 10 : level==3 ? 40 : 80);
        for (unsigned i=0;i<count;++i) {
            auto& s=ring[i];
            // Drivers differ in what they read, so give them textures made for it.
            s.source.copy_from(gpu.convertedTexture(i));
            D3D11_TEXTURE2D_DESC d{};
            s.source->GetDesc(&d);
            if (d.Format!=DXGI_FORMAT_NV12) throw std::runtime_error("Requested input unavailable");
            d.BindFlags=D3D11_BIND_RENDER_TARGET|D3D11_BIND_SHADER_RESOURCE;
            d.MiscFlags=0;
            winrt::check_hresult(device->CreateTexture2D(&d,nullptr,s.own.put()));
            winrt::check_hresult(MFCreateDXGISurfaceBuffer(__uuidof(ID3D11Texture2D),s.own.get(),0,FALSE,s.buffer.put()));
            DWORD size{};
            winrt::check_hresult(s.buffer.as<IMF2DBuffer>()->GetContiguousLength(&size));
            winrt::check_hresult(s.buffer->SetCurrentLength(size));
        }
        events=codec.as<IMFMediaEventGenerator>();
        waiter=std::thread(&WindowsEncoder::observe,this);
        winrt::check_hresult(codec->ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING,0));
        winrt::check_hresult(codec->ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM,0));
        readHeader();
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
            if (completed==submitted) throw std::runtime_error("Invalid completion");
            auto& s=ring[completed%count];
            if (std::abs(p.time-time(s.slot))>5000000/hz) throw std::runtime_error("Pictures came back in another order");
            if (holds(p.data,5) && !holds(p.data,7)) {
                std::lock_guard held(lock);
                p.data.insert(p.data.begin(),header.begin(),header.end());
                ++headers;
            }
            ++completed;
            sink->append(0,s.slot,p.data.data(),p.data.size(),p.ready);
        }
        if (completed<submitted && now()-ring[completed%count].submit>5*frequency()/2)
            throw std::runtime_error("Encoder completion timeout");
    }
    bool available() override {
        collect();
        if (submitted-completed<count && wanted.load()) return true;
        ++starved;
        return false;
    }
    unsigned index() const override { return submitted%count; }
    bool marked(Tick slot) const override { return sink->marked(slot); }
    void encode(Tick slot) override {
        auto& s=ring[index()];
        context->CopyResource(s.own.get(),s.source.get());
        winrt::com_ptr<IMFSample> sample;
        winrt::check_hresult(MFCreateSample(sample.put()));
        winrt::check_hresult(sample->AddBuffer(s.buffer.get()));
        winrt::check_hresult(sample->SetSampleTime(time(slot)));
        winrt::check_hresult(sample->SetSampleDuration(time(slot+1)-time(slot)));
        // Clips start on whole seconds, so never leave that to the driver.
        if (slot%hz==0 && set(CODECAPI_AVEncVideoForceKeyFrame,1)) ++forced;
        s.slot=slot;
        s.submit=now();
        --wanted;
        winrt::check_hresult(codec->ProcessInput(0,sample.get(),0));
        ++submitted;
        peak=std::max(peak,submitted-completed);
    }
    void finish(const std::filesystem::path&) override {
        winrt::check_hresult(codec->ProcessMessage(MFT_MESSAGE_NOTIFY_END_OF_STREAM,0));
        winrt::check_hresult(codec->ProcessMessage(MFT_MESSAGE_COMMAND_DRAIN,0));
        drain();
        WaitForSingleObject(drained.get(),2500);
    }
    void report() const override {
        printf("\"encoder\":{\"name\":\"%ls\",\"pool\":%u,\"peak\":%u,\"starved\":%u,\"busy\":0,\"delayed\":0,"
               "\"packets\":%u,\"forced_keys\":%u,\"added_headers\":%u},",name.c_str(),count,peak,starved,completed,forced,headers);
    }
    unsigned close() noexcept override {
        unsigned failures=0;
        if (codec) {
            codec->ProcessMessage(MFT_MESSAGE_NOTIFY_END_STREAMING,0);
            // Ends the wait for events.
            if (const auto end=codec.try_as<IMFShutdown>()) failures+=FAILED(end->Shutdown());
            else if (found) found->ShutdownObject();
        }
        if (waiter.joinable()) waiter.join();
        events=nullptr; options=nullptr; codec=nullptr; found=nullptr; manager=nullptr;
        for (auto& s : ring) s={};
        context=nullptr;
        if (std::exchange(started,false)) MFShutdown();
        return failures;
    }
    ~WindowsEncoder() override { close(); }
};
