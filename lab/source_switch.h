#pragma once
#include <cmath>
#include <functional>
#include <memory>
#include <winrt/Windows.Security.Authorization.AppCapabilityAccess.h>

// Follow the user between the game window and its monitor inside one encoder
// session. The old source stays on screen until the new one delivers a frame,
// so the replay timeline has no gap. Everything runs on the capture thread.
class SourceSwitch {
    // A few dots of a picture, read without waiting for the graphics card. A
    // game that has drawn nothing yet gives black ones.
    class Dots {
        static constexpr UINT W=8, H=5;
        winrt::com_ptr<ID3D11Texture2D> copy;
        winrt::com_ptr<ID3D11DeviceContext> context;
        bool light{};
        static float half(uint16_t v) {
            const int power=(v>>10)&31;
            return v&0x8000 ? 0.f : std::ldexp(float((v&1023)+(power ? 1024 : 0)),(power ? power : 1)-25);
        }
    public:
        bool asked() const { return copy!=nullptr; }
        void ask(ID3D11Texture2D* from,UINT width,UINT height) {
            winrt::com_ptr<ID3D11Device> card;
            from->GetDevice(card.put());
            card->GetImmediateContext(context.put());
            D3D11_TEXTURE2D_DESC d{};
            from->GetDesc(&d);
            light=d.Format==DXGI_FORMAT_R16G16B16A16_FLOAT;
            width=std::min(width,d.Width); height=std::min(height,d.Height);
            d.Width=W; d.Height=H; d.MipLevels=d.ArraySize=1;
            d.Usage=D3D11_USAGE_STAGING; d.CPUAccessFlags=D3D11_CPU_ACCESS_READ;
            d.BindFlags=d.MiscFlags=0;
            if (FAILED(card->CreateTexture2D(&d,nullptr,copy.put()))) { copy=nullptr; return; }
            for (UINT y=0;y<H;++y) for (UINT x=0;x<W;++x) {
                const UINT at=width*(2*x+1)/(2*W), down=height*(2*y+1)/(2*H);
                const D3D11_BOX box{at,down,0,at+1,down+1,1};
                context->CopySubresourceRegion(copy.get(),0,x,y,0,from,0,&box);
            }
            context->Flush();
        }
        // Empty while the card has not answered yet.
        std::optional<bool> bright() {
            D3D11_MAPPED_SUBRESOURCE m{};
            const auto hr=context->Map(copy.get(),0,D3D11_MAP_READ,D3D11_MAP_FLAG_DO_NOT_WAIT,&m);
            if (hr==DXGI_ERROR_WAS_STILL_DRAWING) return std::nullopt;
            bool found=FAILED(hr);  // Better a dark frame than none.
            for (UINT y=0;y<H && !found;++y) {
                const auto* row=static_cast<const BYTE*>(m.pData)+size_t(y)*m.RowPitch;
                for (UINT i=0;i<W*4 && !found;++i)
                    if (i%4!=3) found=light ? half(reinterpret_cast<const uint16_t*>(row)[i])>.01f : row[i]>12;
            }
            if (SUCCEEDED(hr)) context->Unmap(copy.get(),0);
            copy=nullptr;
            return found;
        }
    };
public:
    using Build = std::function<std::shared_ptr<Conversion>(int width,int height,bool desktop,std::optional<HdrScreen> hdr)>;
    using Size = winrt::Windows::Graphics::SizeInt32;
private:
    struct Source {
        const bool desktop;
        const HWND window;
        HMONITOR monitor{};
        Size size{};
        bool hdr{};
        std::shared_ptr<Conversion> gpu;
        cap::GraphicsCaptureItem item{nullptr};
        cap::Direct3D11CaptureFramePool pool{nullptr};
        cap::GraphicsCaptureSession session{nullptr};
        cap::Direct3D11CaptureFramePool::FrameArrived_revoker arrived;
        bool stale = false;
        // While it waits for its turn: when it was opened, its newest frame,
        // and when the first one came.
        Tick opened{}, first{};
        cap::Direct3D11CaptureFrame held{nullptr};
        Dots dots;
        Source(bool screen,HWND game) : desktop(screen), window(screen ? nullptr : game) {}
        Source(const Source&) = delete;
        ~Source() {
            // A lost display can make teardown fail. There is nothing to keep.
            try { arrived.revoke(); } catch (...) {}
            try { if (held) held.Close(); } catch (...) {}
            try { if (session) session.Close(); } catch (...) {}
            try { if (pool) pool.Close(); } catch (...) {}
        }
    };
    struct Cached { Size size{}; std::optional<HdrScreen> hdr; std::shared_ptr<Conversion> gpu; };
    // Both are empty while no game is open. The desktop is shown then.
    HWND window;
    DWORD pid;
    const Tick frequency;
    const int interval, hz;
    bool gameFirst;
    dx::Direct3D11::IDirect3DDevice device;
    std::shared_ptr<Signal> signal;
    Build build;
    std::array<Cached,2> cache;
    std::unique_ptr<Source> active, pending;
    HMONITOR monitor{};
    winrt::com_ptr<IDXGIFactory1> screens;
    Size hint{};
    bool hintDesktop{}, target{}, proposed{}, announced{}, lastView{};
    Tick proposedAt{}, nextCheck{}, retryAt{}, lostAt{};
    unsigned switches{}, failures{}, opens{}, dark{}, fallbacks{}, refused{};
    Tick slowest{};
    // When the wish for another view began, and how long the last ones took.
    Tick wishedAt{};
    std::vector<double> took;
    // A game that gives no pictures. The desktop is shown for a while instead.
    HWND mute{};
    Tick muteUntil{};

    bool owned() const {
        DWORD owner{};
        return pid && GetWindowThreadProcessId(window,&owner) && owner==pid;
    }
    // Games may replace their window when the display mode changes. The open
    // process handle in the caller prevents this PID from being reused.
    HWND replacement() const {
        if (!pid) return nullptr;
        struct Search { DWORD pid; HWND best; LONG64 area; } search{pid,nullptr,320*180-1};
        EnumWindows([](HWND h,LPARAM data) -> BOOL {
            auto& s=*reinterpret_cast<Search*>(data);
            DWORD owner{};
            RECT r{};
            GetWindowThreadProcessId(h,&owner);
            if (owner==s.pid && IsWindowVisible(h) && !IsIconic(h) && !GetWindow(h,GW_OWNER) &&
                GetWindowTextLengthW(h)>0 && GetWindowRect(h,&r)) {
                const LONG64 area=LONG64(r.right-r.left)*(r.bottom-r.top);
                if (area>s.area) { s.best=h; s.area=area; }
            }
            return TRUE;
        },reinterpret_cast<LPARAM>(&search));
        return search.best;
    }
    bool wantsDesktop(Tick t) const {
        if (mute && window==mute && t<muteUntil) return true;
        if (!owned() || !IsWindowVisible(window) || IsIconic(window)) return true;
        const auto front=GetForegroundWindow();
        // Windows briefly has no foreground window during activation.
        if (!front) return target;
        if (front==window || GetAncestor(front,GA_ROOTOWNER)==window) return false;
        DWORD owner{};
        GetWindowThreadProcessId(front,&owner);
        return owner!=pid;
    }
    // One screen for the desktop, if the user chose one that is there.
    std::wstring chosen;
    HMONITOR fixed{};
    HMONITOR find() const {
        struct Search { const std::wstring& name; HMONITOR found; } search{chosen,nullptr};
        EnumDisplayMonitors(nullptr,nullptr,[](HMONITOR m,HDC,LPRECT,LPARAM data) -> BOOL {
            auto& s=*reinterpret_cast<Search*>(data);
            MONITORINFOEXW info{};
            info.cbSize=sizeof(info);
            if (!GetMonitorInfoW(m,&info) || s.name!=info.szDevice) return TRUE;
            s.found=m;
            return FALSE;
        },reinterpret_cast<LPARAM>(&search));
        return search.found;
    }
    void locate() {
        if (!chosen.empty()) {
            MONITORINFO info{sizeof(info)};
            if (!fixed || !GetMonitorInfoW(fixed,&info)) fixed=find();
            if (fixed) { monitor=fixed; return; }
        }
        if (!owned()) return;
        if (const auto found=MonitorFromWindow(window,MONITOR_DEFAULTTONEAREST)) monitor=found;
    }
    bool matches(const Source& s) const {
        return !s.stale && s.desktop==target && (s.desktop ? s.monitor==monitor : s.window==window);
    }
    std::unique_ptr<Source> open(bool desktop) {
        ++opens;
        auto s=std::make_unique<Source>(desktop,window);
        auto interop=winrt::get_activation_factory<cap::GraphicsCaptureItem,IGraphicsCaptureItemInterop>();
        if (desktop) {
            // Remember the choice. Otherwise the open source never looks right.
            MONITORINFO info{sizeof(info)};
            if (!monitor || !GetMonitorInfoW(monitor,&info))
                monitor=MonitorFromPoint({0,0},MONITOR_DEFAULTTOPRIMARY);
            s->monitor=monitor;
            winrt::check_hresult(interop->CreateForMonitor(s->monitor,
                winrt::guid_of<cap::GraphicsCaptureItem>(),winrt::put_abi(s->item)));
        } else {
            if (!owned()) throw std::runtime_error("Window identity lost");
            winrt::check_hresult(interop->CreateForWindow(window,
                winrt::guid_of<cap::GraphicsCaptureItem>(),winrt::put_abi(s->item)));
        }
        s->size=s->item.Size();
        const auto corrected=std::exchange(hint,Size{});
        if (corrected.Width && hintDesktop==desktop) s->size=corrected;
        if (s->size.Width<320 || s->size.Height<180 || s->size.Width>16384 || s->size.Height>16384)
            throw std::runtime_error("Source size unavailable");
        auto& kept=cache[desktop];
        const auto hdr=hdrScreen(desktop ? s->monitor : MonitorFromWindow(window,MONITOR_DEFAULTTONEAREST));
        s->hdr=hdr.has_value();
        const bool alike=hdr.has_value()==kept.hdr.has_value() &&
            (!hdr || (hdr->white==kept.hdr->white && hdr->peak==kept.hdr->peak));
        if (!kept.gpu || kept.size!=s->size || !alike) {
            kept.gpu=nullptr;
            kept.gpu=build(s->size.Width,s->size.Height,desktop,hdr);
            kept.size=s->size;
            kept.hdr=hdr;
        }
        s->gpu=kept.gpu;
        s->pool=cap::Direct3D11CaptureFramePool::CreateFreeThreaded(device,
            hdr ? dx::DirectXPixelFormat::R16G16B16A16Float : dx::DirectXPixelFormat::B8G8R8A8UIntNormalized,
            desktop ? 3 : 2,s->size);
        s->session=s->pool.CreateCaptureSession(s->item);
        wchar_t shown[2];
        const bool hidden=GetEnvironmentVariableW(L"VESPER_CURSOR",shown,2)==1 && shown[0]==L'0';
        s->session.IsCursorCaptureEnabled(desktop && !hidden);
        s->opened=now();
        try {
            if (auto border=s->session.try_as<cap::IGraphicsCaptureSession3>()) border.IsBorderRequired(false);
        } catch (const winrt::hresult_error&) {}
        if (s->session.try_as<cap::IGraphicsCaptureSession5>()) {
            const int relaxed=std::max(interval,6666666/hz);
            try {
                s->session.MinUpdateInterval(winrt::Windows::Foundation::TimeSpan{
                    desktop || gameFirst ? relaxed : interval});
            } catch (const winrt::hresult_error&) {
                s->session.MinUpdateInterval(winrt::Windows::Foundation::TimeSpan{interval});
            }
        }
        s->arrived=s->pool.FrameArrived(winrt::auto_revoke,[wake=signal](auto const&,auto const&) {
            wake->latest.store(now());
            SetEvent(wake->event.get());
        });
        return s;
    }
    void announce() {
        if (announced && lastView==active->desktop) return;
        if (announced) {
            ++switches;
            // From the change on screen to the first picture of the new view.
            const double ms=wishedAt ? (now()-wishedAt)*1000./frequency : 0;
            if (took.size()<4096) took.push_back(ms);
            fprintf(stderr,"SWITCH %s %.0f\n",active->desktop ? "desktop" : "game",ms);
        }
        announced=true;
        lastView=active->desktop;
        fprintf(stderr,"%s\n",lastView ? "VIEW_DESKTOP" : "VIEW_GAME");
    }
    bool same(Source& s,const cap::Direct3D11CaptureFrame& frame) {
        const auto content=frame.ContentSize();
        if (content==s.size) return true;
        // Keep showing the last good frame until a resized source opens.
        s.stale=true;
        hint=content;
        hintDesktop=s.desktop;
        return false;
    }
    // Returns false once this source has no more frames to give.
    bool pull(Source& s,DeadlinePicker& picker,size_t& seen) {
        for (int i=0;i<4;++i) {
            auto frame=s.pool.TryGetNextFrame();
            if (!frame) return false;
            const auto acquired=now();
            if (!same(s,frame)) { frame.Close(); return false; }
            picker.receive(*s.gpu,frame,seen,frame.SystemRelativeTime().count(),acquired);
            frame.Close();
            ++seen;
        }
        return true;
    }
    // Whether the waiting source has something to show. A game can be black
    // while it starts or comes back, and the old view is better than that.
    bool shows(Source& s,Tick t) {
        if (s.desktop) return true;
        // Then it really is a dark scene.
        if (t-s.first>frequency*7/10) { ++dark; return true; }
        if (!s.dots.asked()) {
            const auto access=s.held.Surface().as<::Windows::Graphics::DirectX::Direct3D11::IDirect3DDxgiInterfaceAccess>();
            winrt::com_ptr<ID3D11Texture2D> texture;
            winrt::check_hresult(access->GetInterface(IID_PPV_ARGS(texture.put())));
            s.dots.ask(texture.get(),UINT(s.size.Width),UINT(s.size.Height));
            return false;
        }
        return s.dots.bright().value_or(false);
    }
    // The source that waits takes over with its newest frame.
    void take_over(DeadlinePicker& picker,size_t& seen) {
        auto& s=*pending;
        while (auto frame=s.pool.TryGetNextFrame()) {
            if (s.held) s.held.Close();
            s.held=nullptr;
            if (!same(s,frame)) { frame.Close(); return; }
            s.held=frame;
            if (!s.first) s.first=now();
        }
        const Tick t=now();
        if (!s.held || !shows(s,t)) return;
        active=std::move(pending);
        picker.use(active->gpu,active->desktop);
        announce();
        auto frame=std::exchange(active->held,nullptr);
        picker.receive(*active->gpu,frame,seen,frame.SystemRelativeTime().count(),t);
        frame.Close();
        ++seen;
    }
    void failed(Tick t) {
        pending.reset();
        ++failures;
        retryAt=t+frequency/2;
        // The game's last picture must not stay for long.
        if (!target && ++refused>=3) { refused=0; give_up(t); }
    }
    // Show the desktop for a while instead of this game.
    void give_up(Tick t) {
        mute=window;
        muteUntil=t+10*frequency;
        ++fallbacks;
        fprintf(stderr,"GAME_SILENT\n");
        pending.reset();
        target=proposed=true;
        wishedAt=t;
        retryAt=0;
    }
public:
    SourceSwitch(HWND game,DWORD process,Tick f,int step,int rate,bool relaxed,
                 dx::Direct3D11::IDirect3DDevice gpu,std::shared_ptr<Signal> wake,Build make)
        : window(game), pid(process), frequency(f), interval(step), hz(rate), gameFirst(relaxed),
          device(std::move(gpu)), signal(std::move(wake)), build(std::move(make)) {
        // Unpackaged apps are normally allowed to hide the capture outline.
        try {
            cap::GraphicsCaptureAccess::RequestAccessAsync(cap::GraphicsCaptureAccessKind::Borderless).get();
        } catch (const winrt::hresult_error&) {}
        wchar_t number[8]{};
        if (GetEnvironmentVariableW(L"VESPER_SCREEN",number,8) && _wtoi(number)>0)
            chosen=L"\\\\.\\DISPLAY"+std::to_wstring(_wtoi(number));
        locate();
        target=proposed=wantsDesktop(now());
        try { active=open(target); }
        catch (...) {
            if (target) throw;
            target=proposed=true;
            // Its outputs were never registered with the encoder.
            cache={};
            hint={};
            active=open(true);
        }
    }
    void start(DeadlinePicker& picker) {
        active->session.StartCapture();
        picker.use(active->gpu,active->desktop);
        announce();
    }
    Conversion& current() const { return *active->gpu; }
    std::shared_ptr<Conversion> first() const { return active->gpu; }
    Size size() const { return active->size; }
    bool desktop() const { return active->desktop; }
    // Follow another game from now on. Its picture appears once it has focus.
    void adopt(HWND game,DWORD process,bool relaxed) {
        window=game; pid=process; gameFirst=relaxed;
        mute=nullptr;
        lostAt=retryAt=nextCheck=0;
        locate();
    }
    // The game has closed. Stay on the desktop until the next one.
    void leave() {
        window=nullptr; pid=0;
        if (!target) wishedAt=now();
        target=proposed=true;
        lostAt=retryAt=nextCheck=0;
    }
    // False after the game's last window has been closed for five seconds.
    bool poll(Tick t) {
        if (t<nextCheck) return true;
        nextCheck=t+frequency/20;
        if (owned()) lostAt=0;
        else if (const auto other=replacement()) {
            window=other;
            lostAt=0;
            fprintf(stderr,"WINDOW %llu\n",reinterpret_cast<unsigned long long>(window));
        } else if (!pid) lostAt=0;
        else if (!lostAt) lostAt=t;
        else if (t-lostAt>5*frequency) return false;
        locate();
        // HDR can be switched on and off while capture runs. Windows says when
        // the screens have changed, which is almost never.
        if (!screens || !screens->IsCurrent()) {
            const bool first=!screens;
            screens=nullptr;
            winrt::check_hresult(CreateDXGIFactory1(IID_PPV_ARGS(screens.put())));
            const auto place=active->desktop ? active->monitor : MonitorFromWindow(active->window,MONITOR_DEFAULTTONEAREST);
            if (!first && hdrScreen(place).has_value()!=active->hdr) active->stale=true;
        }
        // An unplugged monitor gives no more frames, so take another one.
        MONITORINFO info{sizeof(info)};
        if (monitor && active->desktop && !GetMonitorInfoW(monitor,&info)) monitor=nullptr;
        // Ignore focus flickers, such as a tooltip or notification.
        const bool want=wantsDesktop(t);
        if (want!=proposed) { proposed=want; proposedAt=t; }
        if (want!=target && t-proposedAt>=frequency*3/20) { target=want; retryAt=0; wishedAt=proposedAt; }
        if (matches(*active)) { pending.reset(); return true; }
        if (pending && matches(*pending)) {
            // A held frame may only wait for the graphics card's answer.
            if (pending->held) SetEvent(signal->event.get());
            else if (!pending->desktop && t-pending->opened>frequency*3/2) give_up(t);
            return true;
        }
        if (t<retryAt) return true;
        retryAt=t+frequency/8;
        pending.reset();
        const Tick begin=now();
        try {
            pending=open(target);
            pending->session.StartCapture();
            refused=0;
        } catch (const winrt::hresult_error&) {
            failed(t);
        } catch (const std::runtime_error&) {
            failed(t);
        }
        slowest=std::max(slowest,now()-begin);
        return true;
    }
    void drain(DeadlinePicker& picker,size_t& seen) {
        if (pending && !pending->stale) take_over(picker,seen);
        // Leave the signal set if a burst outlasted one bounded pass.
        if (!active->stale && pull(*active,picker,seen)) SetEvent(signal->event.get());
    }
    void close() { pending.reset(); active.reset(); }
    void report() const {
        auto all=took;
        std::sort(all.begin(),all.end());
        const auto at=[&](double part) { return all.empty() ? 0. : all[size_t((all.size()-1)*part)]; };
        printf("\"view_switches\":%u,\"switch_failures\":%u,\"switch_fallbacks\":%u,\"dark_views\":%u,\"source_opens\":%u,"
               "\"hdr\":%s,\"slowest_switch_ms\":%.2f,\"switch_ms\":[%.0f,%.0f,%.0f],",
               switches,failures,fallbacks,dark,opens,cache[0].hdr||cache[1].hdr ? "true" : "false",
               slowest*1000.0/frequency,at(0),at(.5),at(1));
    }
};
