#pragma once
#include "replay_pipe.h"

namespace replay {
// Thread-scoped registration. No key polling, hooks or simulated keyboard input.
// The test mode posts only to this thread's queue and never claims the key.
class SaveKeys {
    static constexpr int keyId = 0x5653;
    UINT vk = VK_F8;
    struct Receipt {
        Slot stamp, slot, ack;
        std::string_view status;
    };
    std::array<Receipt,128> log{};
    std::atomic<unsigned> used{};
    std::atomic<unsigned> announced{};
    std::counting_semaphore<129> notice{0};
    std::thread reporter;
    bool registered = false;
    const bool test;
    unsigned posted{};
    void announce() {
        unsigned i = 0;
        for (;;) {
            notice.acquire();
            if (i == used.load()) return;
            const auto r = log[i%log.size()];
            announced.store(++i);
            fprintf(stderr,"F8 #%u %s (slot %lld)\n",i,r.status.data(),r.slot);
        }
    }
public:
    explicit SaveKeys(bool simulate, bool desktop) : test(simulate) {
        UINT mods = 0;
        wchar_t setting[16]{};
        if (desktop) {
            const DWORD length = GetEnvironmentVariableW(L"VESPER_CLIP_KEY",setting,16);
            if (length) {
                if (length >= 16) throw std::runtime_error("Invalid shortcut");
                wchar_t* tail{};
                const auto code = wcstoul(setting,&tail,10);
                vk = code & 255;
                mods = code >> 8;
                // The same keys as in ui/src/hotkey.rs.
                const bool alone = (vk >= VK_F1 && vk <= VK_F24) || vk == VK_PAUSE || vk == VK_SCROLL || vk == VK_INSERT;
                const bool sign = (vk >= VK_OEM_1 && vk <= VK_OEM_3) || (vk >= VK_OEM_4 && vk <= VK_OEM_8) || vk == VK_OEM_102;
                const bool move = (vk >= VK_PRIOR && vk <= VK_HOME) || vk == VK_DELETE;
                const bool plain = (vk >= 'A' && vk <= 'Z') || (vk >= '0' && vk <= '9');
                if (*tail || mods > 7 || !(alone || ((mods & (MOD_ALT|MOD_CONTROL)) && (plain || sign || move))))
                    throw std::runtime_error("Invalid shortcut");
            }
        }
        MSG message{};
        PeekMessageW(&message,nullptr,WM_HOTKEY,WM_HOTKEY,PM_NOREMOVE);
        if (!test && !RegisterHotKey(nullptr,keyId,MOD_NOREPEAT|mods,vk))
            throw std::runtime_error("Shortcut unavailable");
        registered = !test;
        try { reporter = std::thread([this]{ announce(); }); }
        catch (...) { release(); throw; }
    }
    void release() {
        if (registered) UnregisterHotKey(nullptr,keyId);
        registered = false;
    }
    ~SaveKeys() {
        release();
        notice.release();
        reporter.join();
    }
    void request(Pipe& pipe, Slot origin, Slot frequency, Slot count) {
        const Slot stamp = now();
        if (used.load()-announced.load() >= log.size()) return;
        const Slot slot = coveringSlot(stamp-origin,frequency,pipe.rate);
        const auto status = pipe.request(slot,count,stamp,origin,frequency);
        log[used.load()%log.size()] = {stamp,slot,now(),status};
        ++used;
        notice.release();
    }
    void poll(Pipe& pipe, Slot origin, Slot frequency, Slot count) {
        if (used.load()-announced.load() >= log.size()) return;
        // Long trials exercise wrap and the P28 double save at 90 and 90.25 s.
        const unsigned quarters = count >= 92*fps ? 360 : 6;
        if (test && posted < 2 && now() >= origin + frequency*(quarters+posted)/4) {
            if (!PostThreadMessageW(GetCurrentThreadId(),WM_HOTKEY,keyId,MAKELPARAM(MOD_NOREPEAT,VK_F8)))
                winrt::throw_last_error();
            ++posted;
        }
        MSG message{};
        while (PeekMessageW(&message,nullptr,WM_HOTKEY,WM_HOTKEY,PM_REMOVE)) {
            if (message.wParam != keyId || HIWORD(message.lParam) != vk) continue;
            request(pipe,origin,frequency,count);
            if (used.load()-announced.load() >= log.size()) break;
        }
    }
    void report() const {
        printf("\"hotkeys\":[");
        const unsigned first=used.load()>log.size() ? used.load()-static_cast<unsigned>(log.size()) : 0;
        for (unsigned i=first; i<used.load(); ++i) {
            const auto& r = log[i%log.size()];
            printf("%s{\"id\":%u,\"qpc\":%lld,\"slot\":%lld,\"ack_qpc\":%lld,\"status\":\"%s\"}",
                i!=first ? "," : "",i+1,r.stamp,r.slot,r.ack,r.status.data());
        }
        printf("],");
    }
};
}
