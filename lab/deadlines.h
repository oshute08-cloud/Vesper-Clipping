#pragma once
#include <algorithm>
#include <array>
#include <memory>
#include <optional>
#include "pending_frames.h"

// Every deadline is derived from the same QPC origin. A frame qualifies only
// when both the WGC stamp and the actual dequeue time have passed.
class DeadlinePicker {
    struct Choice {
        Tick slot, due, selected, returned;
        long long sample;
    };
    const Tick origin, frequency, slots, rate;
    Tick next = 0;
    Tick lastStamp = -1;
    int previous = -1;
    bool repeat;
    const bool trace;
    unsigned recovered = 0, pressureRetries = 0;
    unsigned repeats = 0;
    replay::Inputs candidates;
    std::vector<Choice> choices;
    winrt::handle timer;
    unsigned copies = 0, replaced = 0, tooFar = 0;
    // A switching session can sit on a still desktop, where Windows sends no
    // frames. Keep the newest image for as long as nothing changes.
    const bool patient;
    Tick newest = -1;
    unsigned submits = 0;
    bool incomingDesktop = false;
    std::shared_ptr<Conversion> shown, incoming;

    Tick deadline(Tick k) const { return origin + k*frequency/rate; }
    Tick stampLimit(Tick due) const {
        return due/frequency*10000000 + due%frequency*10000000/frequency;
    }
    void arm(Tick minimum100ns=1) {
        if (!timer || next == slots) return;
        LARGE_INTEGER delay;
        delay.QuadPart = -std::max<Tick>(minimum100ns, (deadline(next)-now())*10000000/frequency);
        if (!SetWaitableTimer(timer.get(), &delay, 0, nullptr, nullptr, FALSE))
            winrt::throw_last_error();
    }
public:
    DeadlinePicker(Tick first, Tick f, int seconds, bool timed, bool allowRepeat=false, int hz=120,
                   bool switching=false)
        : origin(first), frequency(f), slots(seconds ? seconds*hz : INT32_MAX), rate(hz),
          repeat(allowRepeat), trace(seconds!=0), patient(switching) {
        if (timed) {
            timer.attach(CreateWaitableTimerExW(nullptr, nullptr,
                CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, TIMER_ALL_ACCESS));
            if (!timer) winrt::throw_last_error();
        }
        if (trace) choices.reserve(static_cast<size_t>(slots));
        arm();
    }
    HANDLE event() const { return timer.get(); }
    bool done() const { return next == slots; }
    Tick limit() const { return slots; }
    unsigned submitted() const { return submits; }
    // Take over after the next fresh frame. Until then deadlines repeat the
    // image still held by the outgoing source.
    void use(std::shared_ptr<Conversion> source, bool desktop) {
        for (auto& c : candidates) c.reset();
        incoming = std::move(source);
        incomingDesktop = desktop;
    }
    std::shared_ptr<Conversion> release() {
        incoming = nullptr;
        return std::exchange(shown,nullptr);
    }

    void receive(Conversion& gpu, cap::Direct3D11CaptureFrame const& frame,
                 size_t sample, Tick stamp, Tick acquired) {
        // Lab mode uses two fixed slots. Selected windows can queue a spare.
        if (patient) newest = stamp = std::max(stamp,newest+1);
        if (stamp <= lastStamp || done()) return;
        Tick k = next;
        if (stamp > stampLimit(deadline(k)) || acquired > deadline(k)) ++k;
        if (k >= slots || stamp > stampLimit(deadline(k)) || acquired > deadline(k)) {
            ++tooFar;
            // The last frame before a screen goes still must not be lost.
            if (!patient) return;
        }
        auto index = static_cast<unsigned>(k % 2);
        if (repeat) index = replay::destination(candidates, previous, k>next,
                                               deadline(next), stampLimit(deadline(next)));
        auto& dest = candidates[index];
        if (dest && dest->stamp >= stamp) return;
        if (dest) ++replaced;
        gpu.copy(frame, index);
        ++copies;
        dest = replay::Pending{stamp, acquired, sample};
    }

    void wake(Conversion& gpu, StripeReader* stripes, NvEncoder* encoder) {
        if (done()) return;
        const Tick t = now();
        if (t < deadline(next)) {
            arm();
            return;
        }
        // Lab measurements never invent missed source presentations.
        Tick current = ((t-origin+1)*rate-1)/frequency;
        // After brief scheduler delays submit the outstanding slots in order.
        // Each slot still uses its own eligibility cutoff. Never compress time.
        if (!trace && current>next && (patient ? replay::canCatchUpSwitch(current-next,rate)
                                               : replay::canCatchUp(current-next,rate))) {
            current=next;
        }
        if (repeat && current != next) throw std::runtime_error("Capture deadline missed");
        if (current >= slots) { next = slots; return; }
        // When the GPU queue fills during catch-up, yield to the completion
        // event and retry this exact slot. Never consume its candidate early.
        if (!trace && encoder && !encoder->available()) {
            ++pressureRetries;
            arm(10000);
            return;
        }
        if (!trace && t>=deadline(next+1)) ++recovered;
        const Tick due = deadline(current);
        int best = -1, spare = -1;
        for (int i=0; i<(repeat ? 3 : 2); ++i) {
            const auto& c = candidates[i];
            if (!c || c->stamp<=lastStamp || c->acquired>due || c->stamp>stampLimit(due)) continue;
            if (best<0 || c->stamp>candidates[best]->stamp) { spare=best; best=i; }
            else if (spare<0 || c->stamp>candidates[spare]->stamp) spare=i;
        }
        // Smooth short delivery bursts only when the older image is still
        // less than 8 ms old at selection. Lab mode always picks the newest.
        if (repeat && spare>=0 && stampLimit(t)-candidates[spare]->stamp<80000
            && encoder && !encoder->marked(current))
            best=spare;
        long long row = -1;
        // In selected-window mode retain the last GPU input for slower games.
        // A pending future candidate overwrites its texture, so never reuse it.
        if (repeat && best < 0 && previous >= 0 && !candidates[previous] &&
            (patient || stampLimit(due)-lastStamp < (trace ? 5000000 : 10000000)) && encoder && (!trace || encoder->available())) {
            (shown ? *shown : gpu).submit(static_cast<unsigned>(previous),encoder->index());
            ++submits;
            encoder->encode(current);
            ++repeats;
            row = -2;
        }
        if (best >= 0 && (!encoder || !trace || encoder->available())) {
            previous = best;
            if (incoming) {
                shown = std::move(incoming);
                shown->present(incomingDesktop);
            }
            gpu.submit(static_cast<unsigned>(best),encoder ? encoder->index() : 0);
            ++submits;
            if (encoder) encoder->encode(current);
            if (stripes) stripes->enqueue(gpu.convertedTexture(), current);
            row = static_cast<long long>(candidates[best]->sample);
            lastStamp = candidates[best]->stamp;
        }
        if (repeat && row == -1) throw std::runtime_error(trace ? "Source stalled or encoder busy" : "Source frame timeout");
        // Prioritise encoder submission. Both the fresh and repeated frame
        // paths retain the selected input until the next acquisition.
        if (!trace && repeat && previous>=0) (shown ? *shown : gpu).publishPreview(static_cast<unsigned>(previous));
        if (trace) choices.push_back({current, due, t, now(), row});
        for (auto& c : candidates)
            if (c && c->stamp <= lastStamp) c.reset();
        next = current+1;
        arm();
    }

    void write(const std::filesystem::path& dir) const {
        if (repeat) printf("\"repeated_frames\":%u,",repeats);
        if (!trace) {
            printf("\"input_copies\":%u,\"superseded_inputs\":%u,\"outside_window\":%u,",copies,replaced,tooFar);
            printf("\"pressure_retries\":%u,",pressureRetries);
            printf("\"origin\":%lld,\"slots\":%lld,\"recovered_slots\":%u,",origin,next,recovered);
            return;
        }
        FILE* out = nullptr;
        if (_wfopen_s(&out, (dir/L"selection.csv").c_str(), L"wx"))
            throw std::runtime_error("Cannot create selection trace");
        fprintf(out, "slot,deadline_qpc,selected_qpc,returned_qpc,sample\n");
        for (auto r : choices)
            fprintf(out, "%lld,%lld,%lld,%lld,%lld\n", r.slot,r.due,r.selected,r.returned,r.sample);
        if (fclose(out)) throw std::runtime_error("Could not finalize selection trace");
        printf("\"origin\":%lld,\"slots\":%lld,\"copies\":%u,\"superseded\":%u,\"outside_pool\":%u,",
               origin, slots, copies, replaced, tooFar);
    }
};
