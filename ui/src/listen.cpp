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
#include <cstdio>
#include <cstring>
#include <future>
#include <memory>
#include <mutex>
#include <new>
#include <string>
#include <vector>
using Microsoft::WRL::ComPtr;

namespace {
constexpr int RATE=48000, MOST=4;

// Source samples, then the finished sample it starts on and its speed.
struct Piece { int64_t from, to, rise[MOST], fall[MOST]; double out, rate; float from_loud[MOST], loud[MOST]; int64_t swell; };
// A song in finished samples. `from` is where it starts inside its file.
struct Song { int64_t at, from, end, rise, fall; float level, clip; };
struct Plan {
    float gain[MOST]{};
    std::vector<Piece> pieces;
    struct Sung { std::wstring tape; Song song; };  // Raw 16-bit stereo.
    std::vector<Sung> songs;
    const Piece* piece(double source) const {
        for (const auto& p:pieces) if (source<double(p.to)) return &p;
        return pieces.empty() ? nullptr : &pieces.back();
    }
    double rate(double source) const { const auto* p=piece(source); return p ? p->rate : 1; }
    double finished(double source) const {
        const auto* p=piece(source);
        return p ? p->out+std::max(0.,source-double(p->from))/p->rate : source;
    }
    bool paced() const {
        return std::any_of(pieces.begin(),pieces.end(),[](const Piece& p) { return std::abs(p.rate-1)>1e-3; });
    }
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
constexpr unsigned NONE=~0u;
// One clip of a timeline: the samples it covers, and its stream for each track.
// Its own sound starts with its first picture, so no error adds up along them.
struct Reel { std::wstring path; int64_t from, to; std::vector<Source> streams; };

constexpr int64_t UNSET=INT64_MIN;
struct Track {
    DWORD stream{};
    UINT32 channels{}, padding{};
    int64_t at=UNSET;            // Source sample of the first one held.
    std::vector<float> held;  // Stereo.
    bool ended{};
    int64_t end() const { return at+int64_t(held.size()/2); }
};

// The tracks of one file.
class Tracks {
    ComPtr<IMFSourceReader> reader;
    int64_t next=-1;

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
            t.ended=!ok || t.channels==0;  // A clip without this track.
        }
        next=to;
    }
public:
    std::vector<Track> tracks;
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
            Track t;
            if (index==NONE) {
                // This clip does not have it. It stays silent.
                t.ended=true;
                tracks.push_back(std::move(t));
                continue;
            }
            if (index>=audio.size()) return false;
            t.stream=audio[index];
            t.padding=padding;
            if (FAILED(reader->SetStreamSelection(t.stream,TRUE)) || FAILED(MFCreateMediaType(&type)) ||
                FAILED(type->SetGUID(MF_MT_MAJOR_TYPE,MFMediaType_Audio)) ||
                FAILED(type->SetGUID(MF_MT_SUBTYPE,MFAudioFormat_Float)) ||
                FAILED(reader->SetCurrentMediaType(t.stream,nullptr,type.Get())) || !describe(t)) return false;
            tracks.push_back(std::move(t));
        }
        return tracks.size()==wanted.size();
    }
    // Decode ahead, so a start or jump does not hold up the audio stream.
    void prepare(int64_t from, int count) {
        from=std::max<int64_t>(0,from);
        if (from<next || from>next+RATE/2) seek(from);
        for (auto& t:tracks) fill(t,from+count);
    }
    void drop(int64_t until) {
        next=std::max<int64_t>(0,until);
        for (auto& t:tracks) {
            const auto used=std::clamp<int64_t>(t.at==UNSET ? 0 : next-t.at,0,int64_t(t.held.size()/2));
            t.held.erase(t.held.begin(),t.held.begin()+ptrdiff_t(used*2));
            if (t.at!=UNSET) t.at+=used;
        }
    }
};

// Reads the tracks of every clip and mixes them at the edit's levels.
class Blend {
    // A clip is opened shortly before it is needed, on another thread, and
    // only the last few stay open.
    using Opened=std::shared_ptr<Tracks>;
    struct Open { size_t reel; std::shared_future<Opened> tracks; unsigned used; };
    static constexpr size_t MOST_OPEN=4;
    std::vector<Reel> reels;
    std::vector<Open> open_ones;
    unsigned turn{};
    int64_t next=-1;
    // Where the piece being heard ends, and the finished sample after it.
    int64_t stop=UNSET;
    double due=0;
    bool astray=false;
    float level[MOST]{}, limit=1;

    size_t reel(int64_t sample) const {
        size_t i=0;
        while (i+1<reels.size() && sample>=reels[i].to) ++i;
        return i;
    }
    Open& wanted(size_t i) {
        for (auto& o:open_ones) if (o.reel==i) { o.used=++turn; return o; }
        if (open_ones.size()>=MOST_OPEN)
            open_ones.erase(std::min_element(open_ones.begin(),open_ones.end(),
                [](const Open& a, const Open& b) { return a.used<b.used; }));
        // The first one is needed right now.
        const auto how=open_ones.empty() ? std::launch::deferred : std::launch::async;
        auto job=std::async(how,[r=reels[i]]() -> Opened {
            const HRESULT com=CoInitializeEx(nullptr,COINIT_MULTITHREADED);
            auto t=std::make_shared<Tracks>();
            if (!t->open(r.path.c_str(),r.streams)) t=nullptr;
            if (SUCCEEDED(com)) CoUninitialize();
            return t;
        });
        open_ones.push_back({i,job.share(),++turn});
        return open_ones.back();
    }
    // Null for a clip that cannot be read. It stays silent.
    Tracks* at(size_t i) { return wanted(i).tracks.get().get(); }
    // Open what is heard next: the clip that follows, or where the edit goes on.
    void look_ahead(const Plan& plan, int64_t from) {
        if (reels.size()<2) return;
        const size_t here=reel(from);
        if (here+1<reels.size() && reels[here].to-from<2*RATE) wanted(here+1);
        const auto* now=plan.piece(double(from));
        if (!now || now->to-from>2*RATE*now->rate) return;
        const double after=now->out+double(now->to-now->from)/now->rate;
        const Piece* follows=nullptr;
        for (const auto& p:plan.pieces)
            if (p.out>after-RATE*.01 && (!follows || p.out<follows->out)) follows=&p;
        if (follows) wanted(reel(follows->from));
    }
public:
    bool open(const std::vector<Reel>& all) {
        reels=all;
        return !reels.empty() && (reels.size()>1 || at(0));
    }
    void prepare(int64_t from, int count) {
        from=std::max<int64_t>(0,from);
        const size_t i=reel(from);
        if (auto* t=at(i)) t->prepare(from-reels[i].from,count);
    }
    void mix(const Plan& plan, int64_t from, int count, float* out) {
        std::fill(out,out+size_t(count)*2,0.f);
        if (from!=next) { stop=UNSET; astray=false; }
        look_ahead(plan,from);
        next=std::max<int64_t>(0,from+count);
        // One clip after the other.
        while (count>0) {
            const size_t i=reel(from);
            const int part=i+1<reels.size() ? int(std::min<int64_t>(count,reels[i].to-from)) : count;
            mix_one(plan,at(i),reels[i].from,from,part,out);
            from+=part;
            count-=part;
            out+=size_t(part)*2;
        }
    }
private:
    void mix_one(const Plan& plan, Tracks* clip, int64_t first, int64_t from, int count, float* out) {
        if (clip) clip->prepare(from-first,count);
        static const std::vector<Track> silent;
        const auto& tracks=clip ? clip->tracks : silent;
        // Level changes take a few milliseconds, which avoids clicks.
        const float glide=1-std::exp(-1.f/(RATE*.006f)), recover=1-std::exp(-1.f/(RATE*.05f));
        auto piece=std::upper_bound(plan.pieces.begin(),plan.pieces.end(),from,
                                    [](int64_t s, const Piece& p) { return s<p.to; });
        for (int i=0;i<count;++i) {
            const int64_t at=from+i;
            while (piece!=plan.pieces.end() && at>=piece->to) ++piece;
            const bool kept=piece!=plan.pieces.end() && at>=piece->from;
            // The next piece of the recording can be elsewhere in the edit. Then
            // this position is only an overrun until the player has jumped.
            if (kept) {
                if (stop!=UNSET && piece->from>=stop) astray=std::abs(piece->out-due)>RATE*.01;
                stop=piece->to;
                due=piece->out+double(piece->to-piece->from)/piece->rate;
            }
            float left=0, right=0;
            for (size_t k=0;k<tracks.size();++k) {
                level[k]+=(plan.gain[k]-level[k])*glide;
                const auto& t=tracks[k];
                const int64_t own=at-first;
                if (!kept || astray || t.at==UNSET || own<t.at || own>=t.end()) continue;
                float gain=level[k];
                const int64_t in=at-piece->from, left_over=piece->to-at;
                if (in<piece->rise[k]) gain*=float(in)/piece->rise[k];
                if (left_over<piece->fall[k]) gain*=float(left_over)/piece->fall[k];
                const float loud=piece->loud[k], was=piece->from_loud[k];
                gain*=in<piece->swell ? was+(loud-was)*float(in)/piece->swell : loud;
                const float* s=&t.held[size_t(own-t.at)*2];
                left+=s[0]*gain;
                right+=s[1]*gain;
            }
            const float peak=std::max(std::abs(left),std::abs(right));
            limit=std::min(peak>1 ? 1/peak : 1.f,limit+(1-limit)*recover);
            out[2*i]=left*limit;
            out[2*i+1]=right*limit;
        }
        if (clip) clip->drop(from-first+count);
    }
public:
    // Playback starts here. Nothing before it matters.
    void settle(const Plan& plan) {
        std::copy(plan.gain,plan.gain+MOST,level);
        stop=UNSET;
        astray=false;
    }
};

// Plays the blend at each piece's speed without changing its pitch. Short
// overlapping grains continue where they match the last one best.
class Stretch {
    static constexpr int HOP=960, REACH=480;
    Blend& blend;
    std::vector<float> in, ready, tail;  // Stereo.
    float window[HOP]{};
    int64_t base{}, follow{};
    double at{};
    bool paced{}, fresh=true;

    const float* sample(int64_t i) const { return &in[size_t(i-base)*2]; }
    void pull(const Plan& plan, int64_t until) {
        const int64_t have=base+int64_t(in.size()/2);
        if (until<=have) return;
        in.resize(size_t(until-base)*2);
        blend.mix(plan,have,int(until-have),&in[size_t(have-base)*2]);
    }
    int64_t best(int64_t want) const {
        int64_t found=want;
        double most=-1e30;
        for (int64_t p=std::max(base,want-REACH);p<=want+REACH;p+=4) {
            double match=0, power=1e-6;
            for (int i=0;i<HOP;i+=6) {
                const float *a=sample(p+i), *b=sample(follow+i);
                const double x=a[0]+a[1], y=b[0]+b[1];
                match+=x*y;
                power+=x*x;
            }
            match/=std::sqrt(power);
            if (match>most) { most=match; found=p; }
        }
        return found;
    }
    void grain(const Plan& plan) {
        const double rate=plan.rate(at);
        const int64_t want=std::llround(at);
        pull(plan,std::max(follow+HOP,want+REACH+2*HOP));
        const int64_t from=fresh ? want : std::abs(rate-1)<1e-3 && std::abs(follow-want)<=REACH ? follow : best(want);
        const size_t old=ready.size();
        ready.resize(old+HOP*2);
        for (int i=0;i<HOP;++i) for (int c=0;c<2;++c) {
            const float now=sample(from+i)[c], later=sample(from+HOP+i)[c];
            ready[old+size_t(i)*2+c]=fresh ? now : tail[size_t(i)*2+c]+now*window[i];
            tail[size_t(i)*2+c]=later*(1-window[i]);
        }
        fresh=false;
        follow=from+HOP;
        at+=HOP*rate;
        const int64_t keep=std::max(base,std::min(follow,std::llround(at)-REACH));
        in.erase(in.begin(),in.begin()+ptrdiff_t(std::min<int64_t>(keep-base,int64_t(in.size()/2))*2));
        base=keep;
    }
public:
    explicit Stretch(Blend& b) : blend(b), tail(HOP*2) {
        for (int i=0;i<HOP;++i) window[i]=.5f-.5f*std::cos(3.14159265f*(i+.5f)/HOP);
    }
    void start(const Plan& plan, double source) {
        at=std::max(0.,source);
        paced=plan.paced();
        fresh=true;
        in.clear();
        ready.clear();
        base=follow=std::llround(at);
    }
    bool suits(const Plan& plan) const { return paced==plan.paced(); }
    // The source sample that comes next.
    double next(const Plan& plan) const { return at-double(ready.size()/2)*plan.rate(at); }
    void mix(const Plan& plan, int count, float* out) {
        if (!paced) {
            blend.mix(plan,std::llround(at),count,out);
            at+=count;
            return;
        }
        while (ready.size()<size_t(count)*2) grain(plan);
        std::copy_n(ready.begin(),size_t(count)*2,out);
        ready.erase(ready.begin(),ready.begin()+ptrdiff_t(count)*2);
    }
};

// A song as raw samples in a file, read as it plays.
class Tape {
    std::wstring path;
    FILE* file{};
    int64_t at=-1;
    std::vector<int16_t> block;
    void close() { if (file) fclose(file); file=nullptr; at=-1; }
public:
    Tape()=default;
    Tape(const Tape&)=delete;
    Tape& operator=(const Tape&)=delete;
    ~Tape() { close(); }
    void add(const std::wstring& tape, const Song& s, int64_t from, int count, float* out) {
        if (path!=tape) {
            close();
            path=tape;
            if (_wfopen_s(&file,path.c_str(),L"rb")) file=nullptr;
        }
        const int64_t start=std::max(from,s.at), end=std::min(from+count,s.end);
        if (!file || start>=end) return;
        const int64_t place=s.from+start-s.at;
        block.resize(size_t(end-start)*2);
        if (place!=at && _fseeki64(file,place*4,SEEK_SET)) { close(); return; }
        const auto got=int64_t(fread(block.data(),4,size_t(end-start),file));
        at=place+got;
        for (int64_t k=0;k<got;++k) {
            const int64_t now=start+k;
            float gain=s.level/32768;
            if (now-s.at<s.rise) gain*=float(now-s.at)/s.rise;
            if (s.end-now<s.fall) gain*=float(s.end-now)/s.fall;
            out[(now-from)*2]+=block[size_t(k)*2]*gain;
            out[(now-from)*2+1]+=block[size_t(k)*2+1]*gain;
        }
    }
};
// All songs over the clip, which gets as quiet as the strictest one asks while
// they play.
class Band {
    std::vector<std::unique_ptr<Tape>> tapes;
    float limit=1;
public:
    void mix(const Plan& plan, int64_t from, int count, float* out) {
        tapes.resize(plan.songs.size());
        if (tapes.empty()) return;
        // Steps aside shortly before each song and comes back after it.
        constexpr double RAMP=RATE*.15;
        for (int i=0;i<count;++i) {
            float low=1, high=1;
            for (const auto& [name,s]:plan.songs) {
                const double at=double(from+i);
                const double in=std::min((at-double(s.at))/RAMP+1,(double(s.end)-at)/RAMP+1);
                const float gain=1-(1-s.clip)*float(std::clamp(in,0.,1.));
                low=std::min(low,gain);
                high=std::max(high,gain);
            }
            out[size_t(i)*2]*=low*high;
            out[size_t(i)*2+1]*=low*high;
        }
        for (size_t i=0;i<tapes.size();++i) {
            if (!tapes[i]) tapes[i]=std::make_unique<Tape>();
            tapes[i]->add(plan.songs[i].tape,plan.songs[i].song,from,count,out);
        }
        const float recover=1-std::exp(-1.f/(RATE*.05f));
        for (int i=0;i<count;++i) {
            float* o=out+size_t(i)*2;
            const float peak=std::max(std::abs(o[0]),std::abs(o[1]));
            limit=std::min(peak>.95f ? .95f/peak : 1.f,limit+(1-limit)*recover);
            o[0]*=limit;
            o[1]*=limit;
        }
    }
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
    std::vector<Reel> reels;
    size_t tracks{};
    std::mutex guard;
    std::condition_variable wake;
    Plan plan;
    double position{}, stamp{}, still{};
    bool rolling{}, stopped{};

    // The source time heard once `ahead` seconds of sound have played.
    bool wanted(double ahead, double& sample) {
        const std::lock_guard lock(guard);
        const double age=now()-stamp;
        sample=(position+(age+ahead)*plan.rate(position*RATE))*RATE;
        return rolling && age<1;  // Do not run on when the window hangs.
    }
public:
    std::atomic<int> state{};
    std::atomic<double> error{};  // Seconds behind the picture, smoothed.
    Listener(std::vector<Reel> all, int n) : reels(std::move(all)), tracks(size_t(n)) {}
    void set(const float* gain, const Piece* pieces, int count) {
        const std::lock_guard lock(guard);
        std::copy(gain,gain+tracks,plan.gain);
        plan.pieces.assign(pieces,pieces+count);
    }
    void sing(const wchar_t* const* tapes, const Song* songs, int count) {
        const std::lock_guard lock(guard);
        plan.songs.clear();
        for (int i=0;i<count;++i) plan.songs.push_back({tapes[i],songs[i]});
    }
    void follow(double at, bool on, double rest) {
        {
            const std::lock_guard lock(guard);
            position=at;
            stamp=now();
            const bool was=still>0;
            still=on ? 0 : rest;
            std::swap(rolling,on);
            if (rolling==on && was==(still>0)) return;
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
        if (!blend.open(reels)) return false;
        blend.settle(plan);
        // The same block size as playback, so jumps and joins are covered.
        Stretch sound(blend);
        Band band;
        sound.start(plan,double(from));
        const auto begin=std::llround(plan.finished(double(from)));
        for (int i=0;i<count;i+=480) {
            const int part=std::min(480,count-i);
            sound.mix(plan,part,out+size_t(i)*2);
            band.mix(plan,begin+i,part,out+size_t(i)*2);
        }
        return true;
    }
    void run() {
        Media media;
        Blend blend;
        if (!blend.open(reels)) { state=-1; return; }
        state=1;
        const int priority=GetThreadPriority(GetCurrentThread());
        SetThreadPriority(GetCurrentThread(),THREAD_PRIORITY_HIGHEST);
        Device device;
        Plan current;
        Stretch sound(blend);
        Band band;
        std::vector<float> block;
        int64_t finished{};
        double drift{};
        float volume{};
        bool active{}, waiting_still{};
        int silent{};
        for (;;) {
            {
                std::unique_lock lock(guard);
                // Without playback there is no open device and no polling.
                if (!device.client) wake.wait(lock,[&] { return stopped || rolling || still>0; });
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
            // The picture stands still. Only songs play on.
            double rest{}, place{};
            {
                const std::lock_guard lock(guard);
                const double age=now()-stamp;
                if (!rolling && still>0 && age<1) {
                    rest=std::max(1e-6,still-age-ahead);
                    place=position*RATE;
                }
            }
            if (rest>0) {
                block.assign(size_t(count)*2,0.f);
                if (!waiting_still) {
                    waiting_still=true;
                    active=false;
                    volume=0;
                    finished=std::llround(current.finished(place)-rest*RATE);
                    // Ready for the moment it moves again.
                    blend.prepare(std::llround(place),RATE/5);
                }
                band.mix(current,finished,count,block.data());
                finished+=count;
                for (int i=0;i<count;++i) {
                    volume=std::min(1.f,volume+1/(RATE*.004f));
                    block[size_t(i)*2]*=volume;
                    block[size_t(i)*2+1]*=volume;
                }
                BYTE* out{};
                if (FAILED(device.render->GetBuffer(UINT32(count),&out))) { device.close(); continue; }
                std::memcpy(out,block.data(),block.size()*4);
                device.render->ReleaseBuffer(UINT32(count),0);
                if (!device.running) device.running=SUCCEEDED(device.client->Start());
                silent=0;
                continue;
            }
            if (waiting_still) {
                waiting_still=false;
                volume=0;
            }
            bool on=wanted(ahead,target);
            if (on && !active) {
                blend.prepare(std::llround(target),RATE/5);
                blend.settle(current);
                // Decoding took a moment, so ask again.
                on=wanted(ahead,target);
                sound.start(current,target);
                finished=std::llround(current.finished(target));
                drift=0;
                active=on;
            } else if (on) {
                const double off=(target-sound.next(current))/std::max(1.,current.rate(target));
                drift+=(off-drift)*std::min(1.,count/(RATE*.3));
                error=drift/RATE;
                // Both run on the audio clock. A larger gap means a jump.
                if (std::abs(off)>RATE*.1 || std::abs(drift)>RATE*.03 || !sound.suits(current)) on=false;
            }
            block.assign(size_t(count)*2,0.f);
            if (active) {
                sound.mix(current,count,block.data());
                band.mix(current,finished,count,block.data());
                finished+=count;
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
// `clips` files after each other. Each has the sample after its last one in
// `ends`, and `count` entries in `streams`.
void* vesper_listen_new(const wchar_t* const* paths, const long long* ends, const Source* streams, int clips, int count) {
    if (count<0 || count>MOST || clips<1) return nullptr;
    std::vector<Reel> all;
    for (int i=0;i<clips;++i) {
        const auto* own=streams+size_t(i)*size_t(count);
        all.push_back({paths[i],i ? ends[i-1] : 0,ends[i],{own,own+count}});
    }
    return new(std::nothrow) Listener(std::move(all),count);
}
void vesper_listen_free(void* p) { delete static_cast<Listener*>(p); }
void vesper_listen_run(void* p) { static_cast<Listener*>(p)->run(); }
void vesper_listen_stop(void* p) { static_cast<Listener*>(p)->stop(); }
void vesper_listen_plan(void* p, const float* gains, const void* pieces, int count) {
    static_cast<Listener*>(p)->set(gains,static_cast<const Piece*>(pieces),count);
}
void vesper_listen_songs(void* p, const wchar_t* const* tapes, const void* songs, int count) {
    static_cast<Listener*>(p)->sing(tapes,static_cast<const Song*>(songs),count);
}
void vesper_listen_follow(void* p, double position, int rolling, double still) {
    static_cast<Listener*>(p)->follow(position,rolling!=0,still);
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
