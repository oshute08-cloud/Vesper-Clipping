// P07-P21 lab window. Readback is restricted to opt-in synthetic diagnostics.
#define NOMINMAX
#include <windows.h>
#include <d3d11.h>
#include <dxgi1_4.h>
#include <psapi.h>
#include <winrt/Windows.Foundation.h>
#include <winrt/Windows.Graphics.Capture.h>
#include <winrt/Windows.Graphics.DirectX.Direct3D11.h>
#include <windows.graphics.capture.interop.h>
#include <windows.graphics.directx.direct3d11.interop.h>
#include <atomic>
#include <cstdio>
#include <filesystem>
#include <memory>
#include <stdexcept>
#include <vector>

namespace cap = winrt::Windows::Graphics::Capture;
namespace dx = winrt::Windows::Graphics::DirectX;
#include "conversion.h"
using Tick = long long;
static Tick now() {
    LARGE_INTEGER t;
    QueryPerformanceCounter(&t);
    return t.QuadPart;
}
#include "stripes.h"
#include "nvenc.h"
#include "amd_encoder.h"
#include "windows_encoder.h"
#include "replay_keys.h"
struct Signal {
    winrt::handle event{CreateEventW(nullptr, FALSE, FALSE, nullptr)};
    std::atomic<Tick> latest{0};
};
#include "deadlines.h"
#include "source_switch.h"
struct Sample { Tick source, signal, acquired, released; };

// Sample outside the deadline loop. DXGI reports this process's current
// residency on the adapter, including allocations cached by the driver.
struct Footprint {
    DWORD handles{};
    PROCESS_MEMORY_COUNTERS_EX memory{};
    DXGI_QUERY_VIDEO_MEMORY_INFO local{};
    explicit Footprint(IDXGIAdapter* adapter) {
        if (!GetProcessHandleCount(GetCurrentProcess(), &handles) ||
            !GetProcessMemoryInfo(GetCurrentProcess(),
                reinterpret_cast<PROCESS_MEMORY_COUNTERS*>(&memory), sizeof(memory)))
            winrt::throw_last_error();
        winrt::com_ptr<IDXGIAdapter3> current;
        winrt::check_hresult(adapter->QueryInterface(IID_PPV_ARGS(current.put())));
        winrt::check_hresult(current->QueryVideoMemoryInfo(0, DXGI_MEMORY_SEGMENT_GROUP_LOCAL, &local));
    }
    void report(const char* phase) const {
        printf("\"%s\":{\"handles\":%lu,\"private_bytes\":%zu,\"local_gpu_bytes\":%llu},",
               phase, handles, memory.PrivateUsage, local.CurrentUsage);
    }
};

static void verify(HWND window, DWORD pid, bool selected, bool anywhere=false) {
    DWORD owner{};
    wchar_t name[64]{};
    if (!pid || !GetWindowThreadProcessId(window, &owner) || owner != pid ||
        !GetClassNameW(window, name, 64))
        throw std::runtime_error("Window identity lost");
    if (selected) {
        if (window == GetShellWindow() || window == GetDesktopWindow() ||
            GetAncestor(window,GA_ROOT) != window ||
            // A switching session shows the desktop while the game is hidden.
            (!anywhere && (!IsWindowVisible(window) || IsIconic(window))) || !wcscmp(name,L"WorkerW") || !wcscmp(name,L"Progman") ||
            !wcscmp(name,L"Shell_TrayWnd") || !wcscmp(name,L"Shell_SecondaryTrayWnd"))
            throw std::runtime_error("Selected window unavailable");
    } else if (wcscmp(name,L"VesperMotionSource"))
        throw std::runtime_error("Counter window identity lost");
}

// Sent by the bridge after the letter G.
struct Adoption { uint64_t window, born; uint32_t pid, relaxed; };
static_assert(sizeof(Adoption)==24);

// Says which encoder a recording on this PC gets: NVIDIA, AMD with the version
// of its library, or WINDOWS with the reason.
static int tellEncoder() {
    winrt::init_apartment(winrt::apartment_type::multi_threaded);
    winrt::com_ptr<ID3D11Device> device;
    winrt::check_hresult(D3D11CreateDevice(nullptr,D3D_DRIVER_TYPE_HARDWARE,nullptr,D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                                           nullptr,0,D3D11_SDK_VERSION,device.put(),nullptr,nullptr));
#ifndef VESPER_AMF_STAND_IN
    if (AmdEncoder::maker(device.get())==0x10de) { puts("NVIDIA"); return 0; }
#endif
    try { AmdEncoder amd; printf("AMD %s\n",amd.probe(device.get()).c_str()); }
    catch (const std::exception& e) { printf("WINDOWS %s\n",e.what()); }
    catch (const winrt::hresult_error& e) { printf("WINDOWS error %08x\n",unsigned(e.code().value)); }
    return 0;
}

int wmain(int argc, wchar_t** argv) try {
    if (argc==2 && !wcscmp(argv[1],L"--encoder")) return tellEncoder();
    const bool geometry = argc == 8 && wcscmp(argv[7], L"--geometry") == 0;
    const bool inspect = geometry || (argc == 8 && wcscmp(argv[7], L"--inspect") == 0);
    const bool continuous = (argc == 15 || argc == 18) && !wcscmp(argv[7],L"--continuous") && !wcscmp(argv[12],L"f8");
    const int hz = continuous && argc==18 ? _wtoi(argv[15]) : 120;
    const int mbps = continuous && argc==18 ? _wtoi(argv[16]) : 40;
    const int length = continuous && argc==18 ? _wtoi(argv[17]) : 60;
    if ((hz!=30 && hz!=60 && hz!=120 && hz!=144 && hz!=240) ||
        (mbps!=25 && mbps!=40 && mbps!=60 && mbps!=90 && mbps!=120) ||
        (length!=15 && length!=30 && length!=60 && length!=120) || length*mbps>7200) return 1;
    const bool selected = continuous || (argc == 14 && !wcscmp(argv[7], L"--selected") && !wcscmp(argv[12],L"f8"));
    const bool rolling = selected || (argc == 13 && wcscmp(argv[7], L"--replay") == 0);
    const bool native = rolling || ((argc == 11 || argc == 12) && wcscmp(argv[7], L"--nvenc") == 0);
    const bool timed = native && argc >= 12;
    const unsigned mode = !timed || wcscmp(argv[11],L"video")==0 ? 0 :
        wcscmp(argv[11],L"rgb")==0 ? 1 : wcscmp(argv[11],L"cs8")==0 ? 8 :
        wcscmp(argv[11],L"cs16")==0 ? 16 : 99;
    if (mode == 99) return 1;
    const unsigned slots = native ? _wtoi(argv[8]) : 1;
    const unsigned preset = native ? _wtoi(argv[9]) : 3;
    const unsigned reset = native ? _wtoi(argv[10]) : 0;
    if (rolling && reset) return 1;
    if (native && ((slots != 4 && slots != 6 && slots != 8) ||
        (preset != 1 && preset != 3 && preset != 5) || (reset && reset != 30))) return 1;
    const bool arrivals = argc == 8 && wcscmp(argv[7], L"--arrivals") == 0;
    const bool every = argc == 8 && wcscmp(argv[7], L"--every") == 0;
    const bool paced = native || inspect || arrivals || (argc == 8 && wcscmp(argv[7], L"--paced") == 0);
    if (!native && argc != 7 && (argc != 8 || (!paced && !every && wcscmp(argv[7], L"--convert") != 0))) return 1;
    const auto window = reinterpret_cast<HWND>(_wcstoui64(argv[1], nullptr, 10));
    const DWORD pid = wcstoul(argv[2], nullptr, 10);
    const int seconds = _wtoi(argv[3]), count = _wtoi(argv[4]), interval = _wtoi(argv[5]);
    if ((continuous ? wcscmp(argv[3],L"0") != 0 : seconds < 1 || seconds > 120) || (count != 2 && count != 3) ||
        (interval != 0 && interval != 10000 && interval != 20000 && interval != 30000 && interval != 41667 && interval != 83333)) return 1;
    wchar_t follow[2]{};
    const bool switching=continuous && GetEnvironmentVariableW(L"VESPER_AUTO_SWITCH",follow,2)==1 &&
                         follow[0]==L'1';
    // A switching session may start on the desktop, before any game is open.
    const bool gameless=switching && !window && !pid;
    if (!gameless) verify(window, pid, selected, switching);
    winrt::handle owner;
    if (continuous) {
        owner.attach(OpenProcess(SYNCHRONIZE,FALSE,wcstoul(argv[14],nullptr,10)));
        if (!owner || WaitForSingleObject(owner.get(),0)!=WAIT_TIMEOUT)
            throw std::runtime_error("Recorder owner unavailable");
    }
    // Stands in for the game's process while there is none. Never signalled.
    const winrt::handle nothing{CreateEventW(nullptr,TRUE,FALSE,nullptr)};
    if (!nothing) winrt::throw_last_error();
    winrt::handle source;
    if (!gameless) source.attach(OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | SYNCHRONIZE, FALSE, pid));
    wchar_t exe[MAX_PATH]{}, self[MAX_PATH]{};
    DWORD len = MAX_PATH;
    if (!gameless && (!source || !QueryFullProcessImageNameW(source.get(), 0, exe, &len) ||
        !GetModuleFileNameW(nullptr, self, MAX_PATH)))
        throw std::runtime_error("Source identity unavailable");
    if (gameless) {
    } else if (selected) {
        FILETIME born{}, exitTime{}, kernel{}, user{};
        if (!GetProcessTimes(source.get(), &born, &exitTime, &kernel, &user) ||
            ((uint64_t(born.dwHighDateTime)<<32) | born.dwLowDateTime) != _wcstoui64(argv[13],nullptr,10))
            throw std::runtime_error("Selected process changed");
    } else if (!std::filesystem::equivalent(exe, std::filesystem::path(self).parent_path()/L"counter.exe"))
        throw std::runtime_error("Target must be the sibling counter.exe");

    winrt::init_apartment(winrt::apartment_type::multi_threaded);
    if (!cap::GraphicsCaptureSession::IsSupported()) throw std::runtime_error("WGC unavailable");
    winrt::com_ptr<ID3D11Device> d3d;
    winrt::check_hresult(D3D11CreateDevice(nullptr, D3D_DRIVER_TYPE_HARDWARE, nullptr,
        D3D11_CREATE_DEVICE_BGRA_SUPPORT, nullptr, 0, D3D11_SDK_VERSION, d3d.put(), nullptr, nullptr));
    auto device = d3d.as<IDXGIDevice>();
    wchar_t priority[2]{};
    const bool gameFirst=continuous && GetEnvironmentVariableW(L"VESPER_GAME_FIRST",priority,2)==1 &&
                         priority[0]==L'1';
    // Only adjust the capture device. Leave the game and OS policies alone.
    const bool gpuLowered=gameFirst && SUCCEEDED(device->SetGPUThreadPriority(-1));
    winrt::com_ptr<IDXGIAdapter> adapter;
    winrt::check_hresult(device->GetAdapter(adapter.put()));
    DXGI_ADAPTER_DESC desc{};
    winrt::check_hresult(adapter->GetDesc(&desc));
    winrt::com_ptr<::IInspectable> inspectable;
    winrt::check_hresult(CreateDirect3D11DeviceFromDXGIDevice(device.get(), inspectable.put()));
    auto interop = winrt::get_activation_factory<cap::GraphicsCaptureItem, IGraphicsCaptureItemInterop>();
    cap::GraphicsCaptureItem item{nullptr};
    winrt::Windows::Graphics::SizeInt32 size{};
    if (!switching) {
        verify(window, pid, selected);
        winrt::check_hresult(interop->CreateForWindow(window, winrt::guid_of<cap::GraphicsCaptureItem>(),
                                                     winrt::put_abi(item)));
        size = item.Size();
    }
    if (selected && !switching && (size.Width < 320 || size.Height < 180))
        throw std::runtime_error("Selected window too small");
    const Footprint baseline(adapter.get());
    std::array<int,4> layout{0,100,50,50};
    if (continuous) {
        wchar_t raw[64]{};
        auto layoutLength=GetEnvironmentVariableW(L"VESPER_FRAMING",raw,64);
        if (layoutLength>=64 || (layoutLength && swscanf_s(raw,L"%d,%d,%d,%d",
                &layout[0],&layout[1],&layout[2],&layout[3])!=4))
            throw std::runtime_error("Invalid capture layout");
    }
    const auto dir = std::filesystem::path(argv[6]).parent_path();
    std::filesystem::path logo;
    wchar_t enabled[2]{};
    if (continuous && GetEnvironmentVariableW(L"VESPER_CLIP_IMAGE",enabled,2)==1 && enabled[0]==L'1')
        logo=dir/L"overlay.rgba";
    PreviewSender preview, liveView, airView;
    Shutter shutter;
    LARGE_INTEGER freq{};
    QueryPerformanceFrequency(&freq);
    const Tick f = freq.QuadPart;
    auto signal = std::make_shared<Signal>();
    if (!signal->event) winrt::throw_last_error();
    // A window on an HDR screen gives light, not ordinary colours. When the
    // screen changes its mode, the check below starts the capture again.
    const auto shownIn=[&] { return hdrScreen(MonitorFromWindow(window,MONITOR_DEFAULTTONEAREST)); };
    const auto bright=continuous && !switching ? shownIn() : std::nullopt;
    std::shared_ptr<Conversion> conversion;
    // Decided by what the session starts with. The encoder keeps it.
    wchar_t lines[8]{};
    const int wanted=continuous && GetEnvironmentVariableW(L"VESPER_LINES",lines,8) ? _wtoi(lines) : 1080;
    if (wanted!=720 && wanted!=1080 && wanted!=1440 && wanted!=2160) throw std::runtime_error("Unknown resolution");
    const auto pictureFor=[wanted](int w,int h) { return Canvas::of(w,h,Canvas::limit(wanted,std::min(w,h))); };
    Canvas canvas=continuous ? pictureFor(size.Width,size.Height) : Canvas{};
    std::unique_ptr<SourceSwitch> sources;
    bool previewReady=false, liveReady=false, airReady=false, shutterReady=false;
    if (switching) {
        sources = std::make_unique<SourceSwitch>(window,pid,f,interval,hz,gameFirst,
            inspectable.as<dx::Direct3D11::IDirect3DDevice>(),signal,
            [&](int w,int h,bool desktop,std::optional<HdrScreen> hdr) {
                if (!conversion) {
                    // A game can start in a small window. Its screen tells how
                    // large it, or the desktop, is going to be.
                    MONITORINFO screen{sizeof(screen)};
                    int there=std::min(w,h);
                    if (!desktop && GetMonitorInfoW(MonitorFromWindow(window,MONITOR_DEFAULTTONEAREST),&screen)) {
                        const RECT& r=screen.rcMonitor;
                        there=std::max(there,int(std::min(r.right-r.left,r.bottom-r.top)));
                    }
                    canvas=Canvas::of(w,h,Canvas::limit(wanted,there));
                }
                // Show the whole screen. A game crop makes no sense there.
                auto made=std::make_shared<Conversion>(d3d,w,h,true,slots,mode,0u,true,hz,
                    desktop ? std::array<int,4>{1,100,50,50} : layout,logo,conversion.get(),true,hdr,canvas);
                if (previewReady) made->subscribe(preview);
                if (liveReady) made->subscribeLive(liveView);
                if (airReady) made->subscribeAir(airView);
                if (shutterReady) made->attach(shutter);
                return made;
            });
        conversion = sources->first();
        size = sources->size();
    } else if (argc >= 8) conversion = std::make_shared<Conversion>(d3d, size.Width, size.Height, paced,
                                                            slots, selected && ((size.Width|size.Height)&1) ? 0 : mode, timed ? seconds : 0, selected,hz,layout,logo,
                                                            nullptr,false,bright,canvas);
    winrt::handle stopRequest, saveRequest, recordRequest, pauseRequest, splitRequest, fileTimer, replayRequest;
    if (continuous) {
        const auto prefix = L"Local\\Vesper-" + dir.filename().wstring();
        stopRequest.attach(CreateEventW(nullptr,FALSE,FALSE,(prefix+L"-stop").c_str()));
        saveRequest.attach(CreateEventW(nullptr,FALSE,FALSE,(prefix+L"-save").c_str()));
        recordRequest.attach(CreateEventW(nullptr,TRUE,FALSE,(prefix+L"-record").c_str()));
        pauseRequest.attach(CreateEventW(nullptr,TRUE,FALSE,(prefix+L"-pause").c_str()));
        splitRequest.attach(CreateEventW(nullptr,FALSE,FALSE,(prefix+L"-split").c_str()));
        fileTimer.attach(CreateWaitableTimerW(nullptr,FALSE,(prefix+L"-timer").c_str()));
        replayRequest.attach(CreateEventW(nullptr,TRUE,TRUE,(prefix+L"-replay").c_str()));
        if (!stopRequest || !saveRequest || !recordRequest || !pauseRequest || !splitRequest || !fileTimer || !replayRequest) winrt::throw_last_error();
        wchar_t begin[8]{};
        // A recording can start without a replay buffer or a clip shortcut.
        if (GetEnvironmentVariableW(L"VESPER_START",begin,8)==6 && !wcscmp(begin,L"record")) {
            wchar_t raw[8]{};
            const int minutes=GetEnvironmentVariableW(L"VESPER_LIMIT",raw,8) ? _wtoi(raw) : 0;
            LARGE_INTEGER due{};
            due.QuadPart=-600000000LL*minutes;
            if (minutes<0 || minutes>120 ||
                (minutes && !SetWaitableTimer(fileTimer.get(),&due,0,nullptr,nullptr,FALSE)))
                throw std::runtime_error("Recording timer unavailable");
            ResetEvent(replayRequest.get());
            SetEvent(recordRequest.get());
        } else {
            SetEvent(replayRequest.get());
            ResetEvent(recordRequest.get());
        }
        const Framing framing(size.Width,size.Height,layout[0],layout[1],layout[2],layout[3],canvas);
        previewReady=preview.init(prefix,d3d.get(),size.Width,size.Height,framing.source);
        if (previewReady) conversion->subscribe(preview);
        liveReady=liveView.init(prefix+L"-live",d3d.get(),size.Width,size.Height,{0,0,size.Width,size.Height});
        if (liveReady) conversion->subscribeLive(liveView);
        // The stream has its own copy, so opening the preview never disturbs it.
        airReady=airView.init(prefix+L"-air",d3d.get(),size.Width,size.Height,{0,0,size.Width,size.Height});
        if (airReady) conversion->subscribeAir(airView);
        shutterReady=shutter.init(prefix);
        if (shutterReady) conversion->attach(shutter);
        // The desktop framing differs from the game layout used above.
        if (switching) conversion->present(sources->desktop());
    }
    std::unique_ptr<replay::Pipe> sink;
    if (rolling) sink = std::make_unique<replay::Pipe>(argv[12],seconds*hz,hz,length,mbps);
    std::unique_ptr<Encoder> encoder;
    if (native) {
        // NVENC first, then AMD's own library. Other cards, and any where those
        // two fail, are used through Windows.
        wchar_t choice[16]{};
        GetEnvironmentVariableW(L"VESPER_ENCODER",choice,16);
        const auto start = [&](std::unique_ptr<Encoder> made) {
            made->open(d3d.get(),*conversion,slots,preset,seconds,reset,dir,sink.get(),mbps);
            encoder = std::move(made);
        };
        if (!continuous || (wcscmp(choice,L"windows") && wcscmp(choice,L"amd"))) {
            try { start(std::make_unique<NvEncoder>()); }
            catch (const std::exception& e) {
                if (!continuous) throw;
                fprintf(stderr,"NVENC_MISSING %s\n",e.what());
            } catch (const winrt::hresult_error&) {
                if (!continuous) throw;
                fprintf(stderr,"NVENC_MISSING\n");
            }
        }
        if (!encoder && wcscmp(choice,L"windows")) {
            try { start(std::make_unique<AmdEncoder>()); }
            catch (const std::exception& e) { fprintf(stderr,"AMF_MISSING %s\n",e.what()); }
            catch (const winrt::hresult_error&) { fprintf(stderr,"AMF_MISSING\n"); }
        }
        if (!encoder) start(std::make_unique<WindowsEncoder>());
    }
    std::unique_ptr<StripeReader> stripes;
    if (inspect) stripes = std::make_unique<StripeReader>(d3d, seconds);
    Tick last_bucket = -1;
    cap::Direct3D11CaptureFramePool pool{nullptr};
    cap::GraphicsCaptureSession session{nullptr};
    if (!switching) {
        pool = cap::Direct3D11CaptureFramePool::CreateFreeThreaded(
            inspectable.as<dx::Direct3D11::IDirect3DDevice>(),
            bright ? dx::DirectXPixelFormat::R16G16B16A16Float : dx::DirectXPixelFormat::B8G8R8A8UIntNormalized,
            count, size);
        session = pool.CreateCaptureSession(item);
        session.IsCursorCaptureEnabled(false);
    }
    // Allow some oversampling for irregular arrivals without paying for
    // every presentation of a high-refresh game. Keep the encode clock intact.
    int requested=gameFirst ? std::max(interval,6666666/hz) : interval;
    if (interval && session) {
        if (!session.try_as<cap::IGraphicsCaptureSession5>())
            throw std::runtime_error("MinUpdateInterval unavailable");
        try {
            session.MinUpdateInterval(winrt::Windows::Foundation::TimeSpan{requested});
        } catch (const winrt::hresult_error&) {
            if (requested==interval) throw;
            requested=interval;
            session.MinUpdateInterval(winrt::Windows::Foundation::TimeSpan{requested});
        }
    }
    const auto applied = session && session.try_as<cap::IGraphicsCaptureSession5>() ?
        session.MinUpdateInterval().count() : -1LL;
    cap::Direct3D11CaptureFramePool::FrameArrived_revoker subscription;
    if (pool) subscription = pool.FrameArrived(winrt::auto_revoke, [signal](auto const&, auto const&) {
        signal->latest.store(now());
        SetEvent(signal->event.get());
    });

    std::vector<Sample> samples;
    const size_t capacity = continuous ? 0 : (seconds + 2) * 1000;
    size_t seen = 0;
    samples.reserve(capacity);
    if (!gameless) verify(window, pid, selected, switching);
    std::unique_ptr<replay::SaveKeys> keys;
    if (rolling && (wcscmp(argv[12],L"f8")==0 || wcscmp(argv[12],L"test-f8")==0))
        keys = std::make_unique<replay::SaveKeys>(wcscmp(argv[12],L"test-f8")==0,continuous);
    if (session) session.StartCapture();
    const Tick start = now();
    if (continuous) sink->recording(recordRequest.get(),pauseRequest.get(),splitRequest.get(),fileTimer.get(),replayRequest.get(),start+f,f);
    Tick end = continuous ? INT64_MAX : start + (seconds + int(paced || every))*f;
    std::unique_ptr<DeadlinePicker> picker;
    const bool usesTimer = paced && !arrivals;
    if (paced) picker = std::make_unique<DeadlinePicker>(start+f, f, seconds, usesTimer,selected,hz,switching);
    if (sources) sources->start(*picker);
    HANDLE events[]{source ? source.get() : nothing.get(), usesTimer ? picker->event() : signal->event.get(), signal->event.get(),
                    encoder ? encoder->event() : nullptr,owner.get(),stopRequest.get(),saveRequest.get()};
    const DWORD eventCount = continuous ? 7 : 4;
    unsigned timerWakes = 0, frameWakes = 0, timeouts = 0;
    bool announced = false;
    bool stopping = false;
    if (continuous) fprintf(stderr,"CANVAS %d %d\n",canvas.w,canvas.h);
    Tick nextControlCheck = start, nextScreenCheck = start+f, nextTurnCheck = start+f, turnedAt = 0;
    // A source of the other orientation is shown smaller. A new start gives it
    // a picture of its own, but empties the replay. So a game gets it soon, for
    // it has hardly been recorded, and the desktop once nothing else is left in
    // the replay. A recording to disk always goes on as it is.
    const auto turned=[&](Tick t) {
        if (t<nextTurnCheck) return false;
        nextTurnCheck=t+f/2;
        const auto shown=sources->size();
        const bool busy=WaitForSingleObject(recordRequest.get(),0)==WAIT_OBJECT_0 || sink->awaiting();
        if (busy || Canvas::of(shown.Width,shown.Height).upright()==canvas.upright()) { turnedAt=0; return false; }
        if (!turnedAt) turnedAt=t;
        return t-turnedAt>=f*(sources->desktop() ? length : 3);
    };
    const auto control = GetStdHandle(STD_INPUT_HANDLE);
    const auto leave = [&] {
        sources->leave();
        events[0]=nothing.get();
        source.close();
        fprintf(stderr,"GAME_LEFT\n");
    };
    // The bridge names a game that came into focus. Check it is still the same.
    const auto adopt = [&](const Adoption& game) {
        const auto next=reinterpret_cast<HWND>(static_cast<uintptr_t>(game.window));
        winrt::handle process{OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION|SYNCHRONIZE,FALSE,game.pid)};
        FILETIME born{}, exitTime{}, kernel{}, user{};
        DWORD holder{};
        if (!process || !GetWindowThreadProcessId(next,&holder) || holder!=game.pid ||
            !GetProcessTimes(process.get(),&born,&exitTime,&kernel,&user) ||
            ((uint64_t(born.dwHighDateTime)<<32) | born.dwLowDateTime) != game.born) {
            fprintf(stderr,"GAME_REFUSED\n");
            return;
        }
        events[0]=process.get();
        source=std::move(process);
        device->SetGPUThreadPriority(game.relaxed ? -1 : 0);
        sources->adopt(next,game.pid,game.relaxed!=0);
        fprintf(stderr,"GAME_ADOPTED %lu\n",game.pid);
    };
    while (now() < end && (!picker || !picker->done())) {
        if (continuous) sink->reportRecording();
        if (sources && !stopping && !sources->poll(now())) leave();
        if (sources && !stopping && turned(now())) throw std::runtime_error("Source turned");
        const DWORD result = keys
            ? MsgWaitForMultipleObjectsEx(eventCount,events,100,QS_HOTKEY,MWMO_INPUTAVAILABLE)
            : WaitForMultipleObjects(native ? 4 : usesTimer ? 3 : 2, events, FALSE, 100);
        if (keys) {
            if (sources && result==WAIT_OBJECT_0) { leave(); continue; }
            if (continuous && (result==WAIT_OBJECT_0+4 || result==WAIT_OBJECT_0)) break;
            if (continuous && result==WAIT_OBJECT_0+5) { stopping=true; keys->release(); }
            if (continuous && result==WAIT_OBJECT_0+6 && !stopping)
                keys->request(*sink,start+f,f,picker->limit());
            // Desktop events wake the wait directly. The bridge pipe is
            // only a fallback and a liveness check in continuous mode.
            if (selected && (!continuous || now() >= nextControlCheck)) {
                nextControlCheck = now()+f/20;
                if (continuous && !switching && now()>=nextScreenCheck) {
                    nextScreenCheck=now()+f;
                    // Known to the bridge as something that a new start puts right.
                    if (shownIn().has_value()!=bright.has_value()) throw std::runtime_error("Source resized");
                }
                DWORD bytes{};
                if (!PeekNamedPipe(control,nullptr,0,nullptr,&bytes,nullptr)) break;
                if (bytes) {
                    char command{};
                    DWORD got{};
                    if (!ReadFile(control,&command,1,&got,nullptr) || !got) break;
                    if (command == 'G') {
                        Adoption game{};
                        DWORD have=0;
                        while (have<sizeof(game) && ReadFile(control,reinterpret_cast<BYTE*>(&game)+have,
                                                             DWORD(sizeof(game))-have,&got,nullptr) && got) have+=got;
                        if (have!=sizeof(game)) break;
                        if (sources && !stopping) adopt(game);
                    }
                    if (command == 'Q') { stopping=true; keys->release(); }
                    if (command == 'S' && !PostThreadMessageW(GetCurrentThreadId(),WM_HOTKEY,0x5653,MAKELPARAM(0,VK_F8)))
                        winrt::throw_last_error();
                }
            }
            if (selected) {
                if (!announced && now() >= start+f) {
                    fprintf(stderr,"ARMED\n");
                    announced = true;
                }
            }
            if (continuous && !stopping && sink->idle()) { stopping=true; keys->release(); }
            if (stopping && !sink->awaiting()) break;
            if (!stopping) keys->poll(*sink,start+f,f,picker->limit());
            if (result >= WAIT_OBJECT_0+4 && result <= WAIT_OBJECT_0+eventCount) continue;
        }
        if (result == WAIT_TIMEOUT) { ++timeouts; continue; }
        if (native && result == WAIT_OBJECT_0+3) {
            encoder->collect();
            continue;
        }
        if (usesTimer && result == WAIT_OBJECT_0+1) {
            ++timerWakes;
            picker->wake(sources ? sources->current() : *conversion, stripes.get(), encoder.get());
            continue;
        }
        if (result != WAIT_OBJECT_0+(usesTimer ? 2 : 1)) throw std::runtime_error("Counter stopped or wait failed");
        ++frameWakes;
        if (sources) { sources->drain(*picker,seen); continue; }
        // An arrival can wake a past deadline, but the new frame cannot
        // be eligible for it. Use the same two-slot selection policy.
        if (arrivals) picker->wake(*conversion, nullptr, nullptr);
        const auto notified = signal->latest.load();
        verify(window, pid, selected);
        for (int i=0; i<count; ++i) {
            auto frame = pool.TryGetNextFrame();
            if (!frame) break;
            const auto acquired = now();
            const auto stamp = frame.SystemRelativeTime().count();
            const auto content = frame.ContentSize();
            if (content.Width != size.Width || content.Height != size.Height)
                throw std::runtime_error("Source resized");
            // A load probe only. Submit at most once per acquisition bucket.
            const Tick bucket = ((acquired - start + 1)*hz - 1)/f;
            if (picker && acquired < end) {
                picker->receive(*conversion, frame, seen, stamp, acquired);
            } else if (conversion && acquired < end && (every ? acquired >= start+f : bucket > last_bucket)) {
                conversion->copy(frame, 0);
                conversion->submit(0);
                last_bucket = bucket;
            }
            frame.Close();
            const auto released = now();
            if (acquired < end) {
                ++seen;
                if (!continuous) {
                    if (samples.size() == capacity) throw std::runtime_error("Trace full");
                    samples.push_back({stamp, notified, acquired, released});
                }
            }
        }
    }
    if (continuous) end=now();
    if (continuous) fprintf(stderr,"STOPPING\n");
    if (keys) keys->release();
    subscription.revoke();
    const Footprint captured(adapter.get());
    if (encoder) encoder->finish(dir);
    if (sink) sink->finish();
    if (geometry) stripes->stageGeometry(d3d, conversion->convertedTexture());
    unsigned converted = 0;
    if (sources) {
        if (auto last=picker->release()) conversion=std::move(last);
        conversion->finish();
        converted = picker->submitted();
        sources->close();
    } else if (conversion) converted = conversion->finish();
    if (geometry && converted == 0) throw std::runtime_error("No converted geometry sample");
    if (session) session.Close();
    if (pool) pool.Close();
    if (encoder && encoder->close()) throw std::runtime_error("Encoder teardown failed");
    if (stripes) stripes->write(std::filesystem::path(argv[6]).parent_path());
    if (!continuous) {
        if (samples.empty()) throw std::runtime_error("No frames");
        FILE* out = nullptr;
        if (_wfopen_s(&out, argv[6], L"wx")) throw std::runtime_error("Trace exists or cannot be opened");
        fprintf(out, "system_100ns,signal_qpc,acquired_qpc,released_qpc\n");
        for (auto row : samples)
            fprintf(out, "%lld,%lld,%lld,%lld\n", row.source, row.signal, row.acquired, row.released);
        if (fclose(out)) return 3;
    }
    printf("{");
    if (keys) keys->report();
    if (continuous) printf("\"game_first\":%s,\"gpu_priority_lowered\":%s,\"input_frames\":%zu,",
                           gameFirst?"true":"false",gpuLowered?"true":"false",seen);
    printf("\"timer_wakes\":%u,\"frame_wakes\":%u,\"wait_timeouts\":%u,",timerWakes,frameWakes,timeouts);
    if (sources) sources->report();
    if (conversion) conversion->report();
    if (encoder) encoder->report();
    encoder.reset();
    sources.reset();
    conversion.reset();
    const Footprint released(adapter.get());
    baseline.report("before_pool");
    captured.report("before_drain");
    released.report("after_release");
    if (picker) picker->write(std::filesystem::path(argv[6]).parent_path());
    printf("\"pid\":%lu,\"hwnd\":%llu,\"frequency\":%lld,\"start\":%lld,\"end\":%lld,"
           "\"buffers\":%d,\"requested_100ns\":%d,\"applied_100ns\":%lld,"
           "\"luid\":\"%lx:%lx\",\"width\":%d,\"height\":%d,\"converted\":%u}\n",
           pid, reinterpret_cast<unsigned long long>(window), f, start, end, count, requested, applied,
           desc.AdapterLuid.HighPart, desc.AdapterLuid.LowPart, size.Width, size.Height, converted);
    return 0;
} catch (const winrt::hresult_error& e) {
    fwprintf(stderr, L"WGC 0x%08x: %ls\n", unsigned(e.code().value), e.message().c_str());
    return 2;
} catch (const std::exception& e) {
    fprintf(stderr, "%s\n", e.what());
    return 2;
}
