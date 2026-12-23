#pragma once
#include <algorithm>
#include <array>
#include <optional>

// Every deadline is derived from the same QPC origin. A frame qualifies only
// when both the WGC stamp and the actual dequeue time have passed.
class DeadlinePicker {
    struct Candidate {
        Tick stamp, acquired;
        size_t sample;
    };
    struct Choice {
        Tick slot, due, selected, returned;
        long long sample;
    };
    const Tick origin, frequency, slots;
    Tick next = 0;
    Tick lastStamp = -1;
    int previous = -1;
    bool repeat;
    unsigned repeats = 0;
    std::array<std::optional<Candidate>, 2> candidates;
    std::vector<Choice> choices;
    winrt::handle timer;
    unsigned copies = 0, replaced = 0, tooFar = 0;

    Tick deadline(Tick k) const { return origin + k*frequency/120; }
    Tick stampLimit(Tick due) const {
        return due/frequency*10000000 + due%frequency*10000000/frequency;
    }
    void arm() {
        if (!timer || next == slots) return;
        LARGE_INTEGER delay;
        delay.QuadPart = -std::max<Tick>(1, (deadline(next)-now())*10000000/frequency);
        if (!SetWaitableTimer(timer.get(), &delay, 0, nullptr, nullptr, FALSE))
            winrt::throw_last_error();
    }
public:
    DeadlinePicker(Tick first, Tick f, int seconds, bool timed, bool allowRepeat=false)
        : origin(first), frequency(f), slots(seconds*120), repeat(allowRepeat) {
        if (timed) {
            timer.attach(CreateWaitableTimerExW(nullptr, nullptr,
                CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, TIMER_ALL_ACCESS));
            if (!timer) winrt::throw_last_error();
        }
        choices.reserve(static_cast<size_t>(slots));
        arm();
    }
    HANDLE event() const { return timer.get(); }
    bool done() const { return next == slots; }

    void receive(Conversion& gpu, cap::Direct3D11CaptureFrame const& frame,
                 size_t sample, Tick stamp, Tick acquired) {
        // One owned copy for the next deadline and at most one for the one after.
        // The wrapped index is not reused until the earlier deadline is retired.
        if (stamp <= lastStamp || done()) return;
        Tick k = next;
        if (stamp > stampLimit(deadline(k)) || acquired > deadline(k)) ++k;
        if (k >= slots || stamp > stampLimit(deadline(k)) || acquired > deadline(k)) {
            ++tooFar;
            return;
        }
        auto index = static_cast<unsigned>(k % 2);
        if (repeat && previous >= 0) {
            // Keep the last presented input intact unless both future slots are needed.
            const auto other = 1u-static_cast<unsigned>(previous);
            if (!candidates[other] || (candidates[other]->acquired <= deadline(next) &&
                candidates[other]->stamp <= stampLimit(deadline(next))) == (k == next))
                index = other;
            else index = static_cast<unsigned>(previous);
        }
        auto& dest = candidates[index];
        if (dest && dest->stamp >= stamp) return;
        if (dest) ++replaced;
        gpu.copy(frame, index);
        ++copies;
        dest = Candidate{stamp, acquired, sample};
    }

    void wake(Conversion& gpu, StripeReader* stripes, NvEncoder* encoder) {
        if (done()) return;
        const Tick t = now();
        if (t < deadline(next)) {
            arm();
            return;
        }
        // Lab measurements never invent missed source presentations.
        const Tick current = ((t-origin+1)*120-1)/frequency;
        if (repeat && current != next) throw std::runtime_error("Capture deadline missed");
        if (current >= slots) { next = slots; return; }
        const Tick due = deadline(current);
        int best = -1;
        for (int i=0; i<2; ++i) {
            const auto& c = candidates[i];
            if (c && c->stamp > lastStamp && c->acquired <= due && c->stamp <= stampLimit(due)
                && (best < 0 || c->stamp > candidates[best]->stamp)) best = i;
        }
        long long row = -1;
        // In selected-window mode retain the last GPU input for slower games.
        // A pending future candidate overwrites its texture, so never reuse it.
        if (repeat && best < 0 && previous >= 0 && !candidates[previous] &&
            stampLimit(due)-lastStamp < 5000000 && encoder && encoder->available()) {
            gpu.submit(static_cast<unsigned>(previous),encoder->index());
            encoder->encode(current);
            ++repeats;
            row = -2;
        }
        if (best >= 0 && (!encoder || encoder->available())) {
            previous = best;
            gpu.submit(static_cast<unsigned>(best),encoder ? encoder->index() : 0);
            if (encoder) encoder->encode(current);
            if (stripes) stripes->enqueue(gpu.convertedTexture(), current);
            row = static_cast<long long>(candidates[best]->sample);
            lastStamp = candidates[best]->stamp;
        }
        if (repeat && row == -1) throw std::runtime_error("Source stalled or encoder busy");
        choices.push_back({current, due, t, now(), row});
        for (auto& c : candidates)
            if (c && c->stamp <= lastStamp) c.reset();
        next = current+1;
        arm();
    }

    void write(const std::filesystem::path& dir) const {
        if (repeat) printf("\"repeated_frames\":%u,",repeats);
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
