#pragma once
// Several programs in one route. Media holds players and browsers. With no
// game open, Game holds every other program. Each program is captured on its
// own and mixed by its timestamps, so nothing that is switched off can slip in.
// A program is found by its sound session, normally before it plays.

static bool among(const std::wstring& exe, std::initializer_list<const wchar_t*> names) {
    for (auto name:names) if (!_wcsicmp(exe.c_str(),name)) return true;
    return false;
}
static bool isMedia(const std::wstring& exe) {
    return among(exe,{L"Spotify.exe",L"chrome.exe",L"msedge.exe",L"firefox.exe",L"opera.exe",L"brave.exe",
        L"vivaldi.exe",L"arc.exe",L"zen.exe",L"librewolf.exe",L"waterfox.exe",L"thorium.exe",L"vlc.exe",
        L"wmplayer.exe",L"Microsoft.Media.Player.exe",L"Video.UI.exe",L"Music.UI.exe",L"mpv.exe",L"mpvnet.exe",
        L"mpc-hc.exe",L"mpc-hc64.exe",L"mpc-be64.exe",L"PotPlayerMini64.exe",L"PotPlayerMini.exe",
        L"AppleMusic.exe",L"AppleTV.exe",L"iTunes.exe",L"Amazon Music.exe",L"TIDAL.exe",L"TIDALPlayer.exe",
        L"Deezer.exe",L"Qobuz.exe",L"foobar2000.exe",L"MusicBee.exe",L"AIMP.exe",L"winamp.exe",
        L"YouTube Music.exe",L"Cider.exe",L"Plex.exe",L"Plexamp.exe",L"Stremio.exe",L"stremio-shell-ng.exe",
        L"Netflix.exe"});
}
static bool isVoice(const std::wstring& exe) {
    return among(exe,{L"Discord.exe",L"DiscordPTB.exe",L"DiscordCanary.exe"});
}

class Crowd {
    static constexpr int64_t RATE=48000, CHUNK=480, LAG=2400, SPAN=48000;
    struct Voice {
        ComPtr<IAudioClient> client;
        ComPtr<IAudioCaptureClient> reader;
        AudioClock clock;
        ~Voice() { if (client) client->Stop(); }
    };
    struct Program { DWORD parent; std::wstring exe; };
    const bool media;
    const DWORD supervisor;
    Handle event{CreateEventW(nullptr,FALSE,FALSE,nullptr),CloseHandle};
    std::map<DWORD,std::unique_ptr<Voice>> voices;
    std::map<DWORD,ULONGLONG> resting;
    std::vector<int32_t> sum=std::vector<int32_t>(SPAN*2);
    std::vector<int16_t> block=std::vector<int16_t>(48016*2), out=std::vector<int16_t>(CHUNK*2);
    int64_t cursor{}, frequency{};
    bool first=true;

    int64_t now() const {
        LARGE_INTEGER t{};
        QueryPerformanceCounter(&t);
        return int64_t(double(t.QuadPart)/double(frequency)*RATE);
    }
    static std::map<DWORD,Program> programs() {
        std::map<DWORD,Program> found;
        Handle list(CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS,0),CloseHandle);
        PROCESSENTRY32W item{};
        item.dwSize=sizeof(item);
        if (Process32FirstW(list.get(),&item)) do {
            found[item.th32ProcessID]={item.th32ParentProcessID,item.szExeFile};
        } while (Process32NextW(list.get(),&item));
        return found;
    }
    // Programs with a sound session on any active output.
    static std::set<DWORD> sounding() {
        std::set<DWORD> found;
        ComPtr<IMMDeviceEnumerator> devices;
        check(CoCreateInstance(__uuidof(MMDeviceEnumerator),nullptr,CLSCTX_ALL,IID_PPV_ARGS(&devices)));
        ComPtr<IMMDeviceCollection> list;
        UINT count=0;
        check(devices->EnumAudioEndpoints(eRender,DEVICE_STATE_ACTIVE,&list));
        check(list->GetCount(&count));
        for (UINT i=0;i<count;++i) {
            ComPtr<IMMDevice> device;
            ComPtr<IAudioSessionManager2> manager;
            ComPtr<IAudioSessionEnumerator> sessions;
            int total=0;
            if (FAILED(list->Item(i,&device)) ||
                FAILED(device->Activate(__uuidof(IAudioSessionManager2),CLSCTX_ALL,nullptr,
                                        reinterpret_cast<void**>(manager.GetAddressOf()))) ||
                FAILED(manager->GetSessionEnumerator(&sessions)) || FAILED(sessions->GetCount(&total))) continue;
            for (int j=0;j<total;++j) {
                ComPtr<IAudioSessionControl> control;
                ComPtr<IAudioSessionControl2> session;
                AudioSessionState current{};
                DWORD pid=0;
                if (FAILED(sessions->GetSession(j,&control)) || FAILED(control.As(&session)) ||
                    FAILED(session->GetState(&current)) || current==AudioSessionStateExpired ||
                    FAILED(session->GetProcessId(&pid)) || !pid) continue;
                found.insert(pid);
            }
        }
        return found;
    }
    // The program and those that started it, nearest first.
    static std::vector<DWORD> line(const std::map<DWORD,Program>& all,DWORD pid) {
        std::vector<DWORD> found;
        while (found.size()<16) {
            const auto at=all.find(pid);
            if (at==all.end() || std::find(found.begin(),found.end(),pid)!=found.end()) break;
            found.push_back(pid);
            pid=at->second.parent;
        }
        return found;
    }
    std::set<DWORD> wanted() const {
        const auto all=programs();
        const auto heard=sounding();
        std::set<DWORD> chosen, other;
        for (DWORD pid:heard) {
            const auto from=line(all,pid);
            if (from.empty()) continue;
            // A web view speaks for the program that shows it.
            std::wstring exe;
            for (DWORD at:from) {
                exe=all.at(at).exe;
                if (_wcsicmp(exe.c_str(),L"msedgewebview2.exe")) break;
            }
            const bool own=std::find(from.begin(),from.end(),supervisor)!=from.end() ||
                           among(exe,{L"Vesper.exe"});
            // Windows starts most programs from Explorer.
            const bool shell=among(exe,{L"explorer.exe"});
            const bool fits=!own && !shell && !isVoice(exe) && isMedia(exe)==media;
            (fits ? chosen : other).insert(pid);
        }
        // Windows captures a program together with everything it started. Leave
        // out one that started something which does not belong in this route.
        std::set<DWORD> mixed;
        for (const auto& [pid,program]:all) {
            if (!other.count(pid) && !isVoice(program.exe) && isMedia(program.exe)==media) continue;
            if (!other.count(pid) && !isVoice(program.exe) && !isMedia(program.exe)) continue;
            const auto from=line(all,pid);
            mixed.insert(from.begin()+(from.empty() ? 0 : 1),from.end());
        }
        std::set<DWORD> roots;
        for (DWORD pid:chosen) {
            if (mixed.count(pid)) continue;
            const auto from=line(all,pid);
            // Do not hear a program twice, through itself and its parent.
            if (std::none_of(from.begin()+1,from.end(),[&](DWORD at) {
                    return chosen.count(at) && !mixed.count(at); })) roots.insert(pid);
        }
        return roots;
    }
    void open(DWORD pid) {
        auto voice=std::make_unique<Voice>();
        voice->client=loopback(pid);
        WAVEFORMATEX format{WAVE_FORMAT_PCM,2,48000,192000,4,16,0};
        // Room for the time it takes to open another program.
        check(voice->client->Initialize(AUDCLNT_SHAREMODE_SHARED,AUDCLNT_STREAMFLAGS_LOOPBACK|
            AUDCLNT_STREAMFLAGS_EVENTCALLBACK|AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM|
            AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY,5000000,0,&format,nullptr));
        check(voice->client->SetEventHandle(event.get()));
        check(voice->client->GetService(IID_PPV_ARGS(&voice->reader)));
        check(voice->client->Start());
        voices[pid]=std::move(voice);
    }
    void look() {
        const auto list=wanted();
        const auto time=GetTickCount64();
        for (auto it=voices.begin();it!=voices.end();) {
            if (list.count(it->first)) ++it;
            else it=voices.erase(it);
        }
        for (DWORD pid:list) {
            if (voices.count(pid) || resting[pid]>time || voices.size()>=16) continue;
            try { open(pid); }
            catch (HRESULT) { resting[pid]=time+3000; }
        }
        for (auto it=resting.begin();it!=resting.end();) {
            if (list.count(it->first)) ++it;
            else it=resting.erase(it);
        }
    }
    void drain(Voice& voice) {
        for (;;) {
            UINT32 frames{};
            check(voice.reader->GetNextPacketSize(&frames));
            if (!frames) return;
            DWORD status{};
            BYTE* data{};
            UINT64 position{},qpc{};
            check(voice.reader->GetBuffer(&data,&frames,&status,&position,&qpc));
            const bool usable=frames && frames<=48000 && data && !(status&AUDCLNT_BUFFERFLAGS_SILENT);
            if (usable) memcpy(block.data(),data,size_t(frames)*4);
            else if (frames<=48000) memset(block.data(),0,size_t(frames)*4);
            check(voice.reader->ReleaseBuffer(frames));
            if (!frames || frames>48000) throw E_FAIL;
            const UINT32 count=voice.clock.align(block,frames,position,qpc,status);
            if (!usable || !qpc || (status&AUDCLNT_BUFFERFLAGS_TIMESTAMP_ERROR)) continue;
            const int64_t at=int64_t(qpc*3+312)/625-cursor;
            for (int64_t i=std::max<int64_t>(0,-at);i<count && at+i<SPAN;++i) {
                const auto slot=size_t((cursor+at+i)%SPAN)*2;
                sum[slot]+=block[size_t(i)*2];
                sum[slot+1]+=block[size_t(i)*2+1];
            }
        }
    }
    void send() {
        int peak=0;
        for (int64_t i=0;i<CHUNK;++i) {
            const auto slot=size_t((cursor+i)%SPAN)*2;
            for (size_t c=0;c<2;++c) {
                const int value=std::clamp(std::exchange(sum[slot+c],0),-32768,32767);
                out[size_t(i)*2+c]=int16_t(value);
                peak=std::max(peak,std::abs(value));
            }
        }
        const UINT64 flags=first ? AUDCLNT_BUFFERFLAGS_DATA_DISCONTINUITY : 0;
        first=false;
        const UINT64 header[]={(UINT64(cursor)*625+1)/3,0,UINT64(CHUNK)|flags<<32,UINT64(peak),UINT64(CHUNK),0};
        if (fwrite(header,1,sizeof(header),stdout)!=sizeof(header) ||
            fwrite(out.data(),4,size_t(CHUNK),stdout)!=size_t(CHUNK)) throw HRESULT_FROM_WIN32(ERROR_BROKEN_PIPE);
        cursor+=CHUNK;
    }
public:
    Crowd(bool players,DWORD parent) : media(players), supervisor(parent) {
        LARGE_INTEGER f{};
        QueryPerformanceFrequency(&f);
        frequency=f.QuadPart;
        if (!event) throw E_FAIL;
    }
    void run(const HANDLE (&parents)[2]) {
        const HANDLE handles[]={parents[0],parents[1],event.get()};
        look();
        auto looked=GetTickCount64();
        cursor=now()-LAG;
        state(true);
        for (;;) {
            // Silence keeps flowing with no program open.
            const DWORD result=WaitForMultipleObjects(3,handles,FALSE,20);
            if (result==WAIT_OBJECT_0 || result==WAIT_OBJECT_0+1 || result==WAIT_FAILED) return;
            if (GetTickCount64()-looked>500) { look(); looked=GetTickCount64(); }
            for (auto it=voices.begin();it!=voices.end();) {
                try { drain(*it->second); ++it; }
                catch (HRESULT) { resting[it->first]=GetTickCount64()+1000; it=voices.erase(it); }
            }
            const int64_t until=now()-LAG;
            // Asleep for a while. The gap stays silent, not late.
            if (until-cursor>SPAN) { std::fill(sum.begin(),sum.end(),0); cursor=until; first=true; }
            bool sent=false;
            while (cursor+CHUNK<=until) { send(); sent=true; }
            if (sent && fflush(stdout)) throw HRESULT_FROM_WIN32(ERROR_BROKEN_PIPE);
        }
    }
};
