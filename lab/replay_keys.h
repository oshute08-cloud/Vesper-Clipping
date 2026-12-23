#pragma once
#include "replay_pipe.h"

namespace replay {
// Thread-scoped registration. No key polling, hooks or simulated keyboard input.
// The test mode posts only to this thread's queue and never claims the key.
class SaveKeys {
    static constexpr int keyId = 0x5653;
    struct Receipt {
        Slot stamp, slot, ack;
        std::string_view status;
    };
    std::array<Receipt,128> log{};
    std::atomic<unsigned> used{};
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
            const auto& r = log[i++];
            fprintf(stderr,"F8 #%u %s (slot %lld)\n",i,r.status.data(),r.slot);
            if (i == log.size()) fprintf(stderr,"F8 session request limit reached\n");
        }
    }
public:
    explicit SaveKeys(bool simulate) : test(simulate) {
        MSG message{};
        PeekMessageW(&message,nullptr,WM_HOTKEY,WM_HOTKEY,PM_NOREMOVE);
        if (!test && !RegisterHotKey(nullptr,keyId,MOD_NOREPEAT,VK_F8))
            throw std::runtime_error("F8 unavailable. Close the other hotkey owner or use scheduled marks.");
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
    void poll(Pipe& pipe, Slot origin, Slot frequency, Slot count) {
        if (used.load() == log.size()) return;
        // Long trials exercise wrap and the P28 double save at 90 and 90.25 s.
        const unsigned quarters = count >= 92*fps ? 360 : 6;
        if (test && posted < 2 && now() >= origin + frequency*(quarters+posted)/4) {
            if (!PostThreadMessageW(GetCurrentThreadId(),WM_HOTKEY,keyId,MAKELPARAM(MOD_NOREPEAT,VK_F8)))
                winrt::throw_last_error();
            ++posted;
        }
        MSG message{};
        while (PeekMessageW(&message,nullptr,WM_HOTKEY,WM_HOTKEY,PM_REMOVE)) {
            const Slot stamp = now();
            if (message.wParam != keyId || HIWORD(message.lParam) != VK_F8) continue;
            const Slot slot = coveringSlot(stamp-origin,frequency);
            const auto status = pipe.request(slot,count);
            log[used.load()] = {stamp,slot,now(),status};
            ++used;
            notice.release();
            if (used.load() == log.size()) { release(); break; }
        }
    }
    void report() const {
        printf("\"hotkeys\":[");
        for (unsigned i=0; i<used.load(); ++i) {
            const auto& r = log[i];
            printf("%s{\"id\":%u,\"qpc\":%lld,\"slot\":%lld,\"ack_qpc\":%lld,\"status\":\"%s\"}",
                i ? "," : "",i+1,r.stamp,r.slot,r.ack,r.status.data());
        }
        printf("],");
    }
};
}
