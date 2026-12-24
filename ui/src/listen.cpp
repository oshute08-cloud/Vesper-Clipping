// Play the separate tracks of a recording together at the edit's levels.
// Media Engine can only play one track, so it stays muted and this follows its
// clock. Runs on one kept thread, with its own decoder and audio stream.
#define NOMINMAX
#include <windows.h>
#include <audioclient.h>
#include <mfapi.h>
#include <mfidl.h>
#include <mfreadwrite.h>
#include <mferror.h>
#include <mmdeviceapi.h>
#include <wrl/client.h>
#include <algorithm>
#include <atomic>
#include <chrono>
#include <cmath>
#include <condition_variable>
#include <cstdint>
#include <cstring>
#include <mutex>
#include <new>
#include <string>
#include <vector>
using Microsoft::WRL::ComPtr;

namespace {
constexpr int RATE=48000, MOST=3;

struct Piece { int64_t from, to, rise[MOST], fall[MOST]; };  // Source samples.
struct Plan {
    float gain[MOST]{};
    std::vector<Piece> pieces;
};

struct Media {
    HRESULT com=CoInitializeEx(nullptr,COINIT_MULTITHREADED), mf=MFStartup(MF_VERSION);
    ~Media() {
        if (SUCCEEDED(mf)) MFShutdown();
        if (SUCCEEDED(com)) CoUninitialize();
    }
};

// `padding` is the encoder's lead-in. The file says to skip it, but the Windows
// source plays it, which would put the sound 21 ms behind the picture.
struct Source { unsigned stream, padding; };

constexpr int64_t UNSET=INT64_MIN;
struct Track {
    DWORD stream{};
    UINT32 channels{}, padding{};
    int64_t at=UNSET;            // Source sample of the first one held.
    std::vector<float> held;  // Stereo.
    bool ended{};
    int64_t end() const { return at+int64_t(held.size()/2); }
};

class Blend {
    ComPtr<IMFSourceReader> reader;
    std::vector<Track> tracks;
    int64_t next=-1;
    float level[MOST]{}, limit=1;

    bool describe(Track& t) {
        ComPtr<IMFMediaType> type;
        UINT32 rate{}, bits{};
        return SUCCEEDED(reader->GetCurrentMediaType(t.stream,&type)) &&
            SUCCEEDED(type->GetUINT32(MF_MT_AUDIO_NUM_CHANNELS,&t.channels)) &&
            SUCCEEDED(type->GetUINT32(MF_MT_AUDIO_SAMPLES_PER_SECOND,&rate)) &&
            SUCCEEDED(type->GetUINT32(MF_MT_AUDIO_BITS_PER_SAMPLE,&bits)) &&
            rate==RATE && bits==32 && (t.channels==1 || t.channels==2);
    }
    void append(Track& t, IMFSample* sample, LONGLONG ticks) {
        ComPtr<IMFMediaBuffer> buffer;
        BYTE* bytes{};
        DWORD size{};
        if (FAILED(sample->ConvertToContiguousBuffer(&buffer)) ||
            FAILED(buffer->Lock(&bytes,nullptr,&size))) return;
        const auto* in=reinterpret_cast<const float*>(bytes);
        int64_t count=size/(4*t.channels), skip=0;
        const int64_t start=std::llround(ticks*(RATE/1.e7))-t.padding;
        if (t.at==UNSET) t.at=start;
        // Times are rounded, so small differences are not gaps.
        const int64_t gap=start-t.end();
        if (gap>2) t.held.resize(t.held.size()+size_t(std::min<int64_t>(gap,10*RATE))*2);
        else if (gap<-2) skip=std::min(count,-gap);
        for (int64_t i=skip;i<count;++i) {
            const float* s=in+i*t.channels;
            t.held.push_back(s[0]);
            t.held.push_back(s[t.channels-1]);
        }
        buffer->Unlock();
    }
    void fill(Track& t, int64_t until) {
        while (!t.ended && (t.at==UNSET || t.end()<until)) {
            DWORD actual{}, flags{};
            LONGLONG ticks{};
            ComPtr<IMFSample> sample;
            if (FAILED(reader->ReadSample(t.stream,0,&actual,&flags,&ticks,&sample)) ||
                (flags&(MF_SOURCE_READERF_ENDOFSTREAM|MF_SOURCE_READERF_ERROR)) ||
                ((flags&MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED) && !describe(t))) t.ended=true;
            else if (sample) append(t,sample.Get(),ticks);
        }
    }
    void seek(int64_t to) {
        // The first decoded block after a jump is incomplete, so start early.
        PROPVARIANT place{};
        place.vt=VT_I8;
        place.hVal.QuadPart=std::max<int64_t>(0,to-RATE/10)*10000000/RATE;
        const bool ok=SUCCEEDED(reader->SetCurrentPosition(GUID_NULL,place));
        for (auto& t:tracks) {
            t.at=UNSET;
            t.held.clear();
            t.ended=!ok;
        }
        next=to;
    }
public:
    // `wanted` counts audio streams in file order.
    bool open(const wchar_t* path, const std::vector<Source>& wanted) {
        if (FAILED(MFCreateSourceReaderFromURL(path,nullptr,&reader)) ||
            FAILED(reader->SetStreamSelection(DWORD(MF_SOURCE_READER_ALL_STREAMS),FALSE))) return false;
        std::vector<DWORD> audio;
        DWORD video{};
        for (DWORD i=0;;++i) {
            ComPtr<IMFMediaType> type;
            GUID major{};
            const auto hr=reader->GetNativeMediaType(i,0,&type);
            if (hr==MF_E_INVALIDSTREAMNUMBER) break;
            if (FAILED(hr) || FAILED(type->GetMajorType(&major))) return false;
            if (major==MFMediaType_Audio) audio.push_back(i);
            if (major==MFMediaType_Video) video=i;
        }
        // Windows can list the streams backwards. See Player::identify.
        if (!audio.empty() && video>audio.back()) std::reverse(audio.begin(),audio.end());
        for (const auto [index,padding]:wanted) {
            ComPtr<IMFMediaType> type;
            if (index>=audio.size()) return false;
            Track t;
            t.stream=audio[index];
            t.padding=padding;
            if (FAILED(reader->SetStreamSelection(t.stream,TRUE)) || FAILED(MFCreateMediaType(&type)) ||
                FAILED(type->SetGUID(MF_MT_MAJOR_TYPE,MFMediaType_Audio)) ||
                FAILED(type->SetGUID(MF_MT_SUBTYPE,MFAudioFormat_Float)) ||
                FAILED(reader->SetCurrentMediaType(t.stream,nullptr,type.Get())) || !describe(t)) return false;
            tracks.push_back(std::move(t));
        }
        return !tracks.empty();
    }
    // Decode ahead, so a start or jump does not hold up the audio stream.
    void prepare(int64_t from, int count) {
        from=std::max<int64_t>(0,from);
        if (from<next || from>next+RATE/2) seek(from);
        for (auto& t:tracks) fill(t,from+count);
    }
    void mix(const Plan& plan, int64_t from, int count, float* out) {
        std::fill(out,out+size_t(count)*2,0.f);
        prepare(from,count);
        // Level changes take a few milliseconds, which avoids clicks.
        const float glide=1-std::exp(-1.f/(RATE*.006f)), recover=1-std::exp(-1.f/(RATE*.05f));
        auto piece=std::upper_bound(plan.pieces.begin(),plan.pieces.end(),from,
                                    [](int64_t s, const Piece& p) { return s<p.to; });
        for (int i=0;i<count;++i) {
            const int64_t at=from+i;
            while (piece!=plan.pieces.end() && at>=piece->to) ++piece;
            const bool kept=piece!=plan.pieces.end() && at>=piece->from;
            float left=0, right=0;
            for (size_t k=0;k<tracks.size();++k) {
                level[k]+=(plan.gain[k]-level[k])*glide;
                const auto& t=tracks[k];
                if (!kept || t.at==UNSET || at<t.at || at>=t.end()) continue;
                float gain=level[k];
                const int64_t in=at-piece->from, left_over=piece->to-at;
                if (in<piece->rise[k]) gain*=float(in)/piece->rise[k];
                if (left_over<piece->fall[k]) gain*=float(left_over)/piece->fall[k];
                const float* s=&t.held[size_t(at-t.at)*2];
                left+=s[0]*gain;
                right+=s[1]*gain;
            }
            const float peak=std::max(std::abs(left),std::abs(right));
            limit=std::min(peak>1 ? 1/peak : 1.f,limit+(1-limit)*recover);
            out[2*i]=left*limit;
            out[2*i+1]=right*limit;
        }
        next=std::max<int64_t>(0,from+count);
        for (auto& t:tracks) {
            const auto used=std::clamp<int64_t>(t.at==UNSET ? 0 : next-t.at,0,int64_t(t.held.size()/2));
            t.held.erase(t.held.begin(),t.held.begin()+ptrdiff_t(used*2));
            if (t.at!=UNSET) t.at+=used;
        }
    }
    void settle(const Plan& plan) { std::copy(plan.gain,plan.gain+MOST,level); }
};

double now() {
    static const double tick=[] {
        LARGE_INTEGER f;
        QueryPerformanceFrequency(&f);
        return 1./double(f.QuadPart);
    }();
    LARGE_INTEGER t;
    QueryPerformanceCounter(&t);
    return double(t.QuadPart)*tick;
}

struct Device {
    ComPtr<IAudioClient> client;
    ComPtr<IAudioRenderClient> render;
    HANDLE ready=CreateEventW(nullptr,FALSE,FALSE,nullptr);
    UINT32 size{};
    double latency{};
    bool running{};
    ~Device() { close(); if (ready) CloseHandle(ready); }
    bool open() {
        ComPtr<IMMDeviceEnumerator> all;
        ComPtr<IMMDevice> device;
        WAVEFORMATEX f{WAVE_FORMAT_IEEE_FLOAT,2,RATE,RATE*8,8,32,0};
        // Muting the engine may mute its whole session, so use another one.
        static const GUID session={0x5d1f2a9c,0x7e43,0x4b0e,{0x9a,0x51,0x3c,0x66,0xd2,0x0f,0x8b,0x17}};
        REFERENCE_TIME delay{};
        if (FAILED(CoCreateInstance(__uuidof(MMDeviceEnumerator),nullptr,CLSCTX_ALL,IID_PPV_ARGS(&all))) ||
            FAILED(all->GetDefaultAudioEndpoint(eRender,eConsole,&device)) ||
            FAILED(device->Activate(__uuidof(IAudioClient),CLSCTX_ALL,nullptr,
                                    reinterpret_cast<void**>(client.ReleaseAndGetAddressOf()))) ||
            FAILED(client->Initialize(AUDCLNT_SHAREMODE_SHARED,AUDCLNT_STREAMFLAGS_EVENTCALLBACK|
                AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM|AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY,
                400000,0,&f,&session)) ||
            FAILED(client->SetEventHandle(ready)) || FAILED(client->GetBufferSize(&size)) ||
            FAILED(client->GetService(IID_PPV_ARGS(&render)))) { close(); return false; }
        latency=SUCCEEDED(client->GetStreamLatency(&delay)) ? delay/1.e7 : 0;
        return true;
    }
    void close() {
        if (client && running) client->Stop();
        running=false;
        render.Reset();
        client.Reset();
    }
};

class Listener {
    std::wstring path;
    std::vector<Source> streams;
    std::mutex guard;
    std::condition_variable wake;
    Plan plan;
    double position{}, stamp{};
    bool rolling{}, stopped{};

    // The source time heard once `ahead` seconds of sound have played.
    bool wanted(double ahead, double& sample) {
        const std::lock_guard lock(guard);
        const double age=now()-stamp;
        sample=(position+age+ahead)*RATE;
        return rolling && age<1;  // Do not run on when the window hangs.
    }
public:
    std::atomic<int> state{};
    std::atomic<double> error{};  // Seconds behind the picture, smoothed.
    Listener(const wchar_t* p, const Source* s, int n) : path(p), streams(s,s+n) {}
    void set(const float* gain, const Piece* pieces, int count) {
        const std::lock_guard lock(guard);
        std::copy(gain,gain+streams.size(),plan.gain);
        plan.pieces.assign(pieces,pieces+count);
    }
    void follow(double at, bool on) {
        {
            const std::lock_guard lock(guard);
            position=at;
            stamp=now();
            std::swap(rolling,on);
            if (rolling==on) return;
        }
        wake.notify_all();
    }
    void stop() {
        { const std::lock_guard lock(guard); stopped=true; }
        wake.notify_all();
    }
    bool render(int64_t from, float* out, int count) {
        Media media;
        Blend blend;
        if (!blend.open(path.c_str(),streams)) return false;
        blend.settle(plan);
        // The same block size as playback, so jumps and joins are covered.
        for (int i=0;i<count;i+=480) blend.mix(plan,from+i,std::min(480,count-i),out+size_t(i)*2);
        return true;
    }
    void run() {
        Media media;
        Blend blend;
        if (!blend.open(path.c_str(),streams)) { state=-1; return; }
        state=1;
        const int priority=GetThreadPriority(GetCurrentThread());
        SetThreadPriority(GetCurrentThread(),THREAD_PRIORITY_HIGHEST);
        Device device;
        Plan current;
        std::vector<float> block;
        int64_t next{};
        double drift{};
        float volume{};
        bool active{};
        int silent{};
        for (;;) {
            {
                std::unique_lock lock(guard);
                // Without playback there is no open device and no polling.
                if (!device.client) wake.wait(lock,[&] { return stopped || rolling; });
                if (stopped) break;
                current=plan;
            }
            if (!device.client) {
                active=false;
                volume=0;
                silent=0;
                if (!device.open()) {
                    std::unique_lock lock(guard);
                    wake.wait_for(lock,std::chrono::seconds(1),[&] { return stopped; });
                    continue;
                }
            }
            if (device.running) WaitForSingleObject(device.ready,100);
            UINT32 waiting{};
            if (FAILED(device.client->GetCurrentPadding(&waiting))) { device.close(); continue; }
            const int count=int(device.size-waiting);
            if (count<=0) continue;
            const double ahead=waiting/double(RATE)+device.latency;
            double target{};
            bool on=wanted(ahead,target);
            if (on && !active) {
                blend.prepare(std::llround(target),RATE/5);
                blend.settle(current);
                // Decoding took a moment, so ask again.
                on=wanted(ahead,target);
                next=std::llround(target);
                drift=0;
                active=on;
            } else if (on) {
                const double off=target-double(next);
                drift+=(off-drift)*std::min(1.,count/(RATE*.3));
                error=drift/RATE;
                // Both run on the audio clock. A larger gap means a jump.
                if (std::abs(off)>RATE*.1 || std::abs(drift)>RATE*.03) on=false;
            }
            block.assign(size_t(count)*2,0.f);
            if (active) {
                blend.mix(current,next,count,block.data());
                next+=count;
                for (int i=0;i<count;++i) {
                    volume=std::clamp(volume+(on ? 1.f : -1.f)/(RATE*.004f),0.f,1.f);
                    block[size_t(i)*2]*=volume;
                    block[size_t(i)*2+1]*=volume;
                }
                if (!on && volume==0) active=false;
            }
            BYTE* out{};
            if (FAILED(device.render->GetBuffer(UINT32(count),&out))) { device.close(); continue; }
            std::memcpy(out,block.data(),block.size()*4);
            device.render->ReleaseBuffer(UINT32(count),0);
            if (!device.running) device.running=SUCCEEDED(device.client->Start());
            silent=active ? 0 : silent+count;
            // Also lets the next start pick up a new default device.
            if (silent>RATE/2) device.close();
        }
        SetThreadPriority(GetCurrentThread(),priority);
    }
};
}

extern "C" {
void* vesper_listen_new(const wchar_t* path, const Source* streams, int count) {
    if (count<1 || count>MOST) return nullptr;
    return new(std::nothrow) Listener(path,streams,count);
}
void vesper_listen_free(void* p) { delete static_cast<Listener*>(p); }
void vesper_listen_run(void* p) { static_cast<Listener*>(p)->run(); }
void vesper_listen_stop(void* p) { static_cast<Listener*>(p)->stop(); }
void vesper_listen_plan(void* p, const float* gains, const void* pieces, int count) {
    static_cast<Listener*>(p)->set(gains,static_cast<const Piece*>(pieces),count);
}
void vesper_listen_follow(void* p, double position, int rolling) {
    static_cast<Listener*>(p)->follow(position,rolling!=0);
}
// 0 opening, 1 ready, -1 the tracks cannot be read.
int vesper_listen_state(void* p, double* error) {
    *error=static_cast<Listener*>(p)->error;
    return static_cast<Listener*>(p)->state;
}
int vesper_listen_render(void* p, long long from, float* out, int count) {
    return static_cast<Listener*>(p)->render(from,out,count);
}
}
