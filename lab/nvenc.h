#pragma once
#include <nvEncodeAPI.h>
#include "encoder.h"
#include <algorithm>
#include <semaphore>
#include <thread>
#include <string>

// Disposable P19/P20/P21 probe. The owner serializes all D3D and driver calls.
// A waiter only observes registered completion events, in submission order.
class NvEncoder final : public Encoder {
    struct Slot {
        winrt::handle event;
        NV_ENC_REGISTERED_PTR registered{};
        NV_ENC_INPUT_PTR mapped{};
        NV_ENC_OUTPUT_PTR output{};
        std::atomic<Tick> ready{0};
        bool listening = false;
        unsigned generation{}, sequence{};
        Tick deadlineSlot{}, beforeMap{}, submit{}, returned{};
    };
    struct Packet {
        unsigned generation, sequence, index, bytes;
        Tick slot, beforeMap, submit, returned, ready, released;
    };
    HMODULE driver{};
    NV_ENCODE_API_FUNCTION_LIST api{};
    void* session{};
    NV_ENC_CONFIG config{};
    NV_ENC_BUFFER_FORMAT format = NV_ENC_BUFFER_FORMAT_NV12;
    NV_ENC_INITIALIZE_PARAMS init{};
    std::array<Slot, 8> ring;
    std::vector<Packet> packets;
    std::vector<DWORD> handles;
    unsigned count{}, submitted{}, completed{}, generation{}, peak{}, starved{}, busy{}, delayed{};
    unsigned restartEvery{}, rejected{}, maxApi{}, preset{}, codecs{}, formats{}, profiles{}, presets{};
    int maxWidth{}, maxHeight{};
    std::counting_semaphore<16> queued{0};
    std::thread waiter;
    std::atomic<bool> stopping{false}, waitFailed{false};
    winrt::handle signal, endEvent;
    bool endRegistered = false;
    FILE* stream{};
    replay::Pipe* sink{};
    bool trace = true;
    bool eos = false;
    const GUID codec = NV_ENC_CODEC_H264_GUID;
    void check(NVENCSTATUS status, const char* op) const {
        if (status == NV_ENC_SUCCESS) return;
        auto detail = session && api.nvEncGetLastErrorString ? api.nvEncGetLastErrorString(session) : nullptr;
        throw std::runtime_error(std::string(op) + " NVENC status " + std::to_string(status)
                                 + " " + (detail ? detail : ""));
    }
    int cap(NV_ENC_CAPS item) {
        NV_ENC_CAPS_PARAM query{};
        query.version = NV_ENC_CAPS_PARAM_VER;
        query.capsToQuery = item;
        int value{};
        check(api.nvEncGetEncodeCaps(session,codec,&query,&value),"capability");
        return value;
    }
    unsigned hz=120, mbps=40, wide=1920, high=1080;
    // Only a rolling capture reads these. Anything unexpected keeps the default.
    static int setting(const wchar_t* name, int usual, std::initializer_list<int> allowed) {
        wchar_t raw[8];
        const DWORD n = GetEnvironmentVariableW(name,raw,8);
        const int value = n && n<8 ? _wtoi(raw) : usual;
        return std::find(allowed.begin(),allowed.end(),value) != allowed.end() ? value : usual;
    }
    void configure(GUID chosen) {
        check(api.nvEncGetEncodeGUIDCount(session,&codecs),"codec count");
        std::vector<GUID> list(codecs);
        check(api.nvEncGetEncodeGUIDs(session,list.data(),codecs,&codecs),"codecs");
        if (std::find(list.begin(),list.end(),codec) == list.end())
            throw std::runtime_error("H.264 unavailable");
        check(api.nvEncGetInputFormatCount(session,codec,&formats),"format count");
        std::vector<NV_ENC_BUFFER_FORMAT> input(formats);
        check(api.nvEncGetInputFormats(session,codec,input.data(),formats,&formats),"formats");
        if (std::find(input.begin(),input.end(),format) == input.end())
            throw std::runtime_error("Requested input unavailable");
        check(api.nvEncGetEncodeProfileGUIDCount(session,codec,&profiles),"profile count");
        list.assign(profiles,GUID{});
        check(api.nvEncGetEncodeProfileGUIDs(session,codec,list.data(),profiles,&profiles),"profiles");
        if (std::find(list.begin(),list.end(),NV_ENC_H264_PROFILE_HIGH_GUID) == list.end())
            throw std::runtime_error("H.264 High unavailable");
        check(api.nvEncGetEncodePresetCount(session,codec,&presets),"preset count");
        list.assign(presets,GUID{});
        check(api.nvEncGetEncodePresetGUIDs(session,codec,list.data(),presets,&presets),"presets");
        if (std::find(list.begin(),list.end(),chosen) == list.end())
            throw std::runtime_error("Requested NVENC preset unavailable");
        maxWidth = cap(NV_ENC_CAPS_WIDTH_MAX);
        maxHeight = cap(NV_ENC_CAPS_HEIGHT_MAX);
        if (maxWidth < int(wide) || maxHeight < int(high) || !cap(NV_ENC_CAPS_ASYNC_ENCODE_SUPPORT))
            throw std::runtime_error("Picture size or asynchronous encode unsupported");
        NV_ENC_PRESET_CONFIG base{};
        base.version = NV_ENC_PRESET_CONFIG_VER;
        base.presetCfg.version = NV_ENC_CONFIG_VER;
        check(api.nvEncGetEncodePresetConfigEx(session,codec,chosen,NV_ENC_TUNING_INFO_LOW_LATENCY,
                                               &base),"preset");
        config = base.presetCfg;
        config.profileGUID = NV_ENC_H264_PROFILE_HIGH_GUID;
        config.gopLength = hz;
        config.frameIntervalP = 1;
        config.frameFieldMode = NV_ENC_PARAMS_FRAME_FIELD_MODE_FRAME;
        auto& rc = config.rcParams;
        rc.averageBitRate = rc.maxBitRate = mbps*1000000;
        const int target = sink ? setting(L"VESPER_QUALITY",20,{0,17,20,24}) : 0;
        if (target) {
            // The chosen bitrate is a ceiling. Quiet scenes stop at a quality
            // target instead of filling replay memory with invisible detail.
            rc.rateControlMode = NV_ENC_PARAMS_RC_VBR;
            rc.averageBitRate = 0;
            rc.targetQuality = static_cast<uint8_t>(target);
            rc.targetQualityLSB = 0;
        } else rc.rateControlMode = NV_ENC_PARAMS_RC_CBR;
        rc.multiPass = NV_ENC_MULTI_PASS_DISABLED;
        rc.enableLookahead = rc.enableTemporalAQ = rc.enableAQ = 0;
        rc.lookaheadDepth = 0;
        if (sink && setting(L"VESPER_ADAPTIVE",0,{0,1})) rc.enableAQ = 1;
        auto& avc = config.encodeCodecConfig.h264Config;
        // By the number of blocks a second, as the standard has it.
        const UINT64 blocks = UINT64((wide+15)/16)*((high+15)/16)*hz;
        avc.level = blocks<=983040 ? NV_ENC_LEVEL_H264_51 : blocks<=2073600 ? NV_ENC_LEVEL_H264_52 :
                    blocks<=4177920 ? NV_ENC_LEVEL_H264_60 : NV_ENC_LEVEL_H264_61;
        avc.idrPeriod = config.gopLength;
        avc.repeatSPSPPS = 1;
        avc.chromaFormatIDC = 1;
        avc.inputBitDepth = avc.outputBitDepth = NV_ENC_BIT_DEPTH_8;
        auto& vui = avc.h264VUIParameters;
        vui.videoSignalTypePresentFlag = vui.colourDescriptionPresentFlag = 1;
        vui.videoFullRangeFlag = 0;
        vui.colourPrimaries = NV_ENC_VUI_COLOR_PRIMARIES_BT709;
        vui.transferCharacteristics = NV_ENC_VUI_TRANSFER_CHARACTERISTIC_BT709;
        vui.colourMatrix = NV_ENC_VUI_MATRIX_COEFFS_BT709;
        init.version = NV_ENC_INITIALIZE_PARAMS_VER;
        init.encodeGUID = codec;
        init.presetGUID = chosen;
        init.tuningInfo = NV_ENC_TUNING_INFO_LOW_LATENCY;
        init.darWidth = init.encodeWidth = init.maxEncodeWidth = wide;
        init.darHeight = init.encodeHeight = init.maxEncodeHeight = high;
        init.frameRateNum = hz;
        init.frameRateDen = 1;
        init.enableEncodeAsync = init.enablePTD = 1;
        init.encodeConfig = &config;
        check(api.nvEncInitializeEncoder(session,&init),"initialize");
    }

    void observe() {
        for (unsigned seq=0;;++seq) {
            queued.acquire();
            if (stopping.load()) return;
            auto& s = ring[seq%count];
            if (WaitForSingleObject(s.event.get(),2500) != WAIT_OBJECT_0) {
                waitFailed = true;
                SetEvent(signal.get());
                return;
            }
            s.ready.store(now());
            SetEvent(signal.get());
        }
    }
    bool reclaim(unsigned gen, unsigned seq, Tick ready) {
        auto& s = ring[seq%count];
        if (!replay::canReclaim(s,generation,completed,gen,seq)) return false;
        NV_ENC_LOCK_BITSTREAM lock{};
        lock.version = NV_ENC_LOCK_BITSTREAM_VER;
        lock.outputBitstream = s.output;
        check(api.nvEncLockBitstream(session,&lock),"lock");
        const unsigned bytes = lock.bitstreamSizeInBytes;
        bool valid = lock.outputTimeStamp == static_cast<uint64_t>(s.deadlineSlot) && bytes;
        std::exception_ptr error;
        if (valid && sink) {
            try { sink->append(gen,s.deadlineSlot,lock.bitstreamBufferPtr,bytes,ready); }
            catch (...) { error = std::current_exception(); }
        } else if (valid) valid = fwrite(lock.bitstreamBufferPtr,1,bytes,stream) == bytes;
        check(api.nvEncUnlockBitstream(session,s.output),"unlock");
        check(api.nvEncUnmapInputResource(session,s.mapped),"unmap");
        s.mapped = nullptr;
        s.ready.store(0);
        ++completed;
        if (error) std::rethrow_exception(error);
        if (!valid) throw std::runtime_error("Output timestamp mismatch or write failed");
        if (trace) packets.push_back({gen,seq,seq%count,bytes,s.deadlineSlot,s.beforeMap,
                           s.submit,s.returned,ready,now()});
        return true;
    }
    void drain() {
        while (completed < submitted) {
            collect();
            if (completed < submitted && WaitForSingleObject(signal.get(),3000) != WAIT_OBJECT_0)
                throw std::runtime_error("NVENC drain timeout");
        }
    }
    void reconfigure() {
        drain();
        NV_ENC_RECONFIGURE_PARAMS change{};
        change.version = NV_ENC_RECONFIGURE_PARAMS_VER;
        config.rcParams.averageBitRate = config.rcParams.maxBitRate =
            generation%2 == 0 ? 30000000 : 40000000;
        change.reInitEncodeParams = init;
        change.resetEncoder = 1;
        change.forceIDR = 1;
        check(api.nvEncReconfigureEncoder(session,&change),"reconfigure");
        DWORD live{};
        if (!GetProcessHandleCount(GetCurrentProcess(),&live)) winrt::throw_last_error();
        handles.push_back(live);
        ++generation;
    }
    void flush() {
        NV_ENC_PIC_PARAMS end{};
        end.version = NV_ENC_PIC_PARAMS_VER;
        end.encodePicFlags = NV_ENC_PIC_FLAG_EOS;
        end.completionEvent = endEvent.get();
        check(api.nvEncEncodePicture(session,&end),"end of stream");
        eos = true;
        drain();
        if (WaitForSingleObject(endEvent.get(),2500) != WAIT_OBJECT_0)
            throw std::runtime_error("NVENC EOS timeout");
    }
public:
    void open(ID3D11Device* device, Conversion& gpu, unsigned slots, unsigned level, int seconds,
              unsigned resetInterval, const std::filesystem::path& dir, replay::Pipe* output,
              unsigned bitrate) override {
        if (output) hz = output->rate;
        mbps = bitrate;
        sink = output;
        trace = seconds!=0;
        count = slots;
        if (gpu.rgbInputToEncoder()) format = NV_ENC_BUFFER_FORMAT_ARGB;
        preset = level;
        restartEvery = resetInterval;
        packets.reserve(seconds*120);
        if (restartEvery) handles.reserve(seconds*120/restartEvery);
        driver = LoadLibraryExW(L"nvEncodeAPI64.dll",nullptr,LOAD_LIBRARY_SEARCH_SYSTEM32);
        if (!driver) winrt::throw_last_error();
        auto version = reinterpret_cast<decltype(&NvEncodeAPIGetMaxSupportedVersion)>(
            GetProcAddress(driver,"NvEncodeAPIGetMaxSupportedVersion"));
        auto create = reinterpret_cast<decltype(&NvEncodeAPICreateInstance)>(
            GetProcAddress(driver,"NvEncodeAPICreateInstance"));
        if (!version || !create) throw std::runtime_error("NVENC entry points unavailable");
        check(version(&maxApi),"version");
        if (maxApi < ((NVENCAPI_MAJOR_VERSION<<4) | NVENCAPI_MINOR_VERSION))
            throw std::runtime_error("Driver predates NVENC header");
        api.version = NV_ENCODE_API_FUNCTION_LIST_VER;
        check(create(&api),"API");
        NV_ENC_OPEN_ENCODE_SESSION_EX_PARAMS params{};
        params.version = NV_ENC_OPEN_ENCODE_SESSION_EX_PARAMS_VER;
        params.deviceType = NV_ENC_DEVICE_TYPE_DIRECTX;
        params.device = device;
        params.apiVersion = NVENCAPI_VERSION;
        check(api.nvEncOpenEncodeSessionEx(&params,&session),"open");
        D3D11_TEXTURE2D_DESC picture{};
        gpu.convertedTexture(0)->GetDesc(&picture);
        wide=picture.Width; high=picture.Height;
        configure(level == 1 ? NV_ENC_PRESET_P1_GUID :
                  level == 3 ? NV_ENC_PRESET_P3_GUID : NV_ENC_PRESET_P5_GUID);
        for (unsigned i=0;i<count;++i) {
            auto& s = ring[i];
            NV_ENC_REGISTER_RESOURCE reg{};
            reg.version = NV_ENC_REGISTER_RESOURCE_VER;
            reg.resourceType = NV_ENC_INPUT_RESOURCE_TYPE_DIRECTX;
            reg.width = wide;
            reg.height = high;
            reg.resourceToRegister = gpu.convertedTexture(i);
            reg.bufferFormat = format;
            reg.bufferUsage = NV_ENC_INPUT_IMAGE;
            check(api.nvEncRegisterResource(session,&reg),"register texture");
            s.registered = reg.registeredResource;
            NV_ENC_CREATE_BITSTREAM_BUFFER bitstream{};
            bitstream.version = NV_ENC_CREATE_BITSTREAM_BUFFER_VER;
            check(api.nvEncCreateBitstreamBuffer(session,&bitstream),"create bitstream");
            s.output = bitstream.bitstreamBuffer;
            s.event.attach(CreateEventW(nullptr,FALSE,FALSE,nullptr));
            if (!s.event) winrt::throw_last_error();
            NV_ENC_EVENT_PARAMS event{};
            event.version = NV_ENC_EVENT_PARAMS_VER;
            event.completionEvent = s.event.get();
            check(api.nvEncRegisterAsyncEvent(session,&event),"register event");
            s.listening = true;
        }
        endEvent.attach(CreateEventW(nullptr,FALSE,FALSE,nullptr));
        if (!endEvent) winrt::throw_last_error();
        NV_ENC_EVENT_PARAMS endParams{};
        endParams.version = NV_ENC_EVENT_PARAMS_VER;
        endParams.completionEvent = endEvent.get();
        check(api.nvEncRegisterAsyncEvent(session,&endParams),"register EOS");
        endRegistered = true;
        if (!sink && _wfopen_s(&stream,(dir/L"native.h264").c_str(),L"wbx"))
            throw std::runtime_error("Cannot create encoded output");
        signal.attach(CreateEventW(nullptr,FALSE,FALSE,nullptr));
        if (!signal) winrt::throw_last_error();
        waiter = std::thread(&NvEncoder::observe,this);
    }
    HANDLE event() const override { return signal.get(); }
    void collect() override {
        if (waitFailed) throw std::runtime_error("NVENC completion event timeout");
        while (completed < submitted) {
            auto& s = ring[completed%count];
            const auto ready = s.ready.load();
            if (!ready) break;
            if (!reclaim(s.generation,completed,ready)) throw std::runtime_error("Invalid completion");
        }
    }
    bool available() override {
        collect();
        if (restartEvery && submitted && submitted%restartEvery == 0) reconfigure();
        if (submitted-completed < count) return true;
        ++starved;
        return false;
    }
    unsigned index() const override { return submitted%count; }
    bool marked(Tick slot) const override { return sink && sink->marked(slot); }
    void encode(Tick slot) override {
        auto& s = ring[index()];
        if (s.mapped || s.ready.load()) throw std::runtime_error("Slot still busy");
        s.beforeMap = now();
        NV_ENC_MAP_INPUT_RESOURCE map{};
        map.version = NV_ENC_MAP_INPUT_RESOURCE_VER;
        map.registeredResource = s.registered;
        check(api.nvEncMapInputResource(session,&map),"map");
        s.mapped = map.mappedResource;
        s.generation = generation;
        s.sequence = submitted;
        s.deadlineSlot = slot;
        if (restartEvery && generation && submitted%restartEvery == 0) {
            // Inject a late generation token against a newly mapped slot. Use
            // the current sequence so that only the generation can reject it.
            if (reclaim(generation-1,submitted,now())) throw std::runtime_error("Stale event accepted");
            ++rejected;
        }
        NV_ENC_PIC_PARAMS pic{};
        pic.version = NV_ENC_PIC_PARAMS_VER;
        pic.inputWidth = wide;
        pic.inputHeight = high;
        pic.inputBuffer = s.mapped;
        pic.bufferFmt = map.mappedBufferFmt;
        pic.pictureStruct = NV_ENC_PIC_STRUCT_FRAME;
        pic.frameIdx = submitted;
        pic.inputTimeStamp = slot;
        pic.inputDuration = 1;
        pic.outputBitstream = s.output;
        pic.completionEvent = s.event.get();
        s.submit = now();
        auto status = api.nvEncEncodePicture(session,&pic);
        if (status == NV_ENC_ERR_ENCODER_BUSY && completed < submitted) {
            ++busy;
            if (WaitForSingleObject(signal.get(),5) == WAIT_OBJECT_0) {
                collect();
                status = api.nvEncEncodePicture(session,&pic);
            }
        }
        s.returned = now();
        if (status == NV_ENC_ERR_NEED_MORE_INPUT) ++delayed;
        else check(status,"submit");
        ++submitted;
        peak = std::max(peak,submitted-completed);
        queued.release();
    }
    void finish(const std::filesystem::path& dir) override {
        flush();
        auto file = std::exchange(stream,nullptr);
        if (file && fclose(file)) throw std::runtime_error("Encoded output flush failed");
        if (!trace) return;
        FILE* out{};
        if (_wfopen_s(&out,(dir/L"encode.csv").c_str(),L"wx")) throw std::runtime_error("Trace exists");
        fprintf(out,"generation,sequence,index,bytes,slot,map_qpc,submit_qpc,return_qpc,ready_qpc,released_qpc\n");
        for (auto& p : packets)
            fprintf(out,"%u,%u,%u,%u,%lld,%lld,%lld,%lld,%lld,%lld\n",p.generation,p.sequence,
                    p.index,p.bytes,p.slot,p.beforeMap,p.submit,p.returned,p.ready,p.released);
        if (fclose(out)) throw std::runtime_error("Encode trace flush failed");
    }
    void report() const override {
        if (restartEvery) {
            printf("\"reconfigure_handles\":[");
            for (size_t i=0; i<handles.size(); ++i) printf("%s%lu",i ? "," : "",handles[i]);
            printf("],");
        }
        printf("\"encoder\":{\"driver_api\":%u,\"codecs\":%u,\"formats\":%u,\"profiles\":%u,"
               "\"presets\":%u,\"max_width\":%d,\"max_height\":%d,\"preset\":%u,\"pool\":%u,"
               "\"peak\":%u,\"starved\":%u,\"busy\":%u,\"delayed\":%u,\"packets\":%u,"
               "\"reconfigure_every\":%u,\"stale_rejected\":%u},",
               maxApi,codecs,formats,profiles,presets,maxWidth,maxHeight,preset,count,peak,starved,
               busy,delayed,completed,restartEvery,rejected);
    }
    // Normal runs report failed destruction. During exception unwinding
    // continue releasing every resource without masking the original error.
    unsigned close() noexcept override {
        unsigned failures = 0;
        if (waiter.joinable()) {
            if (!eos) {
                try { flush(); } catch (...) {}
            }
            stopping = true;
            queued.release();
            waiter.join();
        }
        if (stream && fclose(std::exchange(stream,nullptr))) ++failures;
        if (session) {
            if (endRegistered) {
                NV_ENC_EVENT_PARAMS event{};
                event.version = NV_ENC_EVENT_PARAMS_VER;
                event.completionEvent = endEvent.get();
                failures += api.nvEncUnregisterAsyncEvent(session,&event) != NV_ENC_SUCCESS;
            }
            for (auto& s : ring) {
                if (s.mapped) failures += api.nvEncUnmapInputResource(session,s.mapped) != NV_ENC_SUCCESS;
                if (s.listening) {
                    NV_ENC_EVENT_PARAMS event{};
                    event.version = NV_ENC_EVENT_PARAMS_VER;
                    event.completionEvent = s.event.get();
                    failures += api.nvEncUnregisterAsyncEvent(session,&event) != NV_ENC_SUCCESS;
                }
                if (s.output) failures += api.nvEncDestroyBitstreamBuffer(session,s.output) != NV_ENC_SUCCESS;
                if (s.registered) failures += api.nvEncUnregisterResource(session,s.registered) != NV_ENC_SUCCESS;
            }
            failures += api.nvEncDestroyEncoder(session) != NV_ENC_SUCCESS;
            session = nullptr;
        }
        if (driver && !FreeLibrary(std::exchange(driver,nullptr))) ++failures;
        return failures;
    }
    ~NvEncoder() override { close(); }
};
