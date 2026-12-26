#pragma once
#ifndef NOMINMAX
#define NOMINMAX
#endif
#include <windows.h>
#include "replay.h"
#include <array>
#include <atomic>
#include <cstdio>
#include <fcntl.h>
#include <io.h>
#include <optional>
#include <semaphore>
#include <string_view>
#include <string>
#include <thread>

namespace replay {
// Two leases total, including the active write. No disk or pipe I/O in append.
// The lab supervisor reads ASCII range headers, then exactly 'bytes' of H.264.
class Pipe {
    History history;
    std::deque<Slot> marks;
    struct Timing { Slot mark{}, ready{}, origin{}, frequency{}; };
    Timing pending[2]{}, timing[2]{};
    unsigned acceptedCount{}, serviced{};
    HANDLE recordEvent{}, pauseEvent{}, splitEvent{}, fileTimer{}, replayEvent{};
    bool paused{};
    // Replay and disk recording share one encoder but switch independently.
    // Parts never exceed ten seconds, so eleven cover one without replay.
    static constexpr unsigned recordingSeconds=11;
    const unsigned replaySeconds;
    bool replaying=true;
    size_t spare{};
    Slot replayStart{}, floors[2]{};
    const char* replayNotice{};
    static bool on(HANDLE event) { return WaitForSingleObject(event,0)==WAIT_OBJECT_0; }
    void switchReplay(Slot slot) {
        const bool wanted=on(replayEvent);
        // An accepted clip still needs the full range.
        if (wanted==replaying || (!wanted && !marks.empty())) return;
        replaying=wanted;
        history.retain(wanted ? replaySeconds : recordingSeconds);
        // Never include pictures from while replay was off in a later clip.
        if (wanted) replayStart=slot;
        replayNotice=wanted ? "REPLAY_ON" : "REPLAY_OFF";
    }
    Slot partStart=-1, sessionStart{}, sessionFreq{}, last=-1, lastReady{};
    bool part[2]{};
    const char* notice{};
    // A full queue abandons the optional recording, never a reserved F8 save.
    bool split() {
        if (partStart<0 || last<partStart) return true;
        const unsigned i=submitted.load();
        const Slot from=partStart;
        partStart=-1;
        if (!failed && i-completed.load()+marks.size()<jobs.size() && history.hasReserve()) {
            try {
                jobs[i%2]=history.snapshot(from);
                timing[i%2]={sessionStart+last*sessionFreq/rate,lastReady,sessionStart,sessionFreq};
                part[i%2]=true;
                ++submitted;
                available.release();
                return true;
            } catch (const std::exception&) {}
        }
        ResetEvent(recordEvent);
        notice="PART_FAILED";
        return false;
    }
    void boundary(Slot slot) {
        const bool enabled=WaitForSingleObject(recordEvent,0)==WAIT_OBJECT_0;
        const bool pause=WaitForSingleObject(pauseEvent,0)==WAIT_OBJECT_0;
        const bool cut=WaitForSingleObject(splitEvent,0)==WAIT_OBJECT_0;
        const bool expired=enabled && WaitForSingleObject(fileTimer,0)==WAIT_OBJECT_0;
        if (!enabled || expired) {
            if (expired) ResetEvent(recordEvent);
            if (pause) ResetEvent(pauseEvent);
            if ((paused || partStart>=0) && split()) notice=expired ? "PART_TIMED" : "PART_OFF";
            paused=false;
            return;
        }
        if (paused && pause) return;
        if (partStart<0) {
            if (pause) ResetEvent(pauseEvent);
            paused=false;
            partStart=slot;
            notice="PART_ON";
        } else if (pause) {
            if (split()) {
                paused=true;
                notice="PART_PAUSED";
            }
        } else if ((cut || slot-partStart>=Slot(rate)*10) && split()) {
            partStart=slot;
        }
    }
    const bool continuous;
    Slot previous = -1;
    std::array<std::optional<Clip>,2> jobs;
    std::counting_semaphore<3> available{0};
    std::atomic<unsigned> submitted{}, completed{};
    std::atomic<bool> failed{};
    std::thread worker;

    void drain() {
        for (;;) {
            available.acquire();
            unsigned i = completed.load();
            if (i == submitted.load()) return;
            auto& job = jobs[i%jobs.size()];
            const auto& t = timing[i%2];
            bool ok = !failed && (continuous
                ? fprintf(stdout,part[i%2] ? "PART %lld %lld %zu %lld %lld %lld %lld\n" : "LIVE %lld %lld %zu %lld %lld %lld %lld %lld\n",
                    job->first,job->last,job->bytes,t.mark,t.ready,t.origin,t.frequency,floors[i%2])
                : fprintf(stdout,"CLIP %lld %lld %zu\n",job->first,job->last,job->bytes)) > 0;
            for (auto& p : job->pages) {
                if (ok) ok = fwrite(p->data.get(),1,p->used,stdout) == p->used;
                p.reset();
            }
            if (!ok || fflush(stdout)) failed = true;
            job.reset();
            ++completed;
        }
    }
    void join() {
        if (worker.joinable()) {
            available.release();
            worker.join();
        }
    }
public:
    const unsigned rate;
    explicit Pipe(std::wstring_view spec, Slot count, unsigned hz=fps, unsigned length=60, unsigned mbps=40)
        : history(65536,budgetFor(mbps,length),reserveBytes,hz,length), replaySeconds(length), continuous(count==0), rate(hz) {
        const bool interactive = spec == L"f8" || spec == L"test-f8";
        while (!interactive && !spec.empty()) {
            const auto end = spec.find(L',');
            auto field = spec.substr(0,end);
            if (field.empty() || field.size()>6 || field.find_first_not_of(L"0123456789") != field.npos)
                throw std::invalid_argument("Bad replay slot");
            const Slot mark = std::stoll(std::wstring(field));
            if (mark >= count || (!marks.empty() && marks.back() >= mark) || marks.size() == 32)
                throw std::invalid_argument("Invalid replay mark order or range");
            marks.push_back(mark);
            if (end == spec.npos) break;
            spec.remove_prefix(end+1);
        }
        if ((!interactive && marks.empty()) || spec.empty() || _setmode(_fileno(stdout),_O_BINARY) == -1)
            throw std::invalid_argument("Missing replay marks or output");
        worker = std::thread([this]{ drain(); });
    }
    ~Pipe() { join(); }
    // Called outside the encoder lock on the capture owner thread.
    void reportRecording() {
        if (notice) {
            fprintf(stderr,"%s\n",notice);
            notice=nullptr;
        }
        if (replayNotice) {
            fprintf(stderr,"%s\n",replayNotice);
            replayNotice=nullptr;
        }
    }
    void recording(HANDLE event, HANDLE pause, HANDLE cut, HANDLE timer, HANDLE replay,
                   Slot start, Slot freq) {
        replayEvent=replay;
        replaying=on(replay);
        if (!replaying) history.retain(recordingSeconds);
        recordEvent=event;
        pauseEvent=pause;
        splitEvent=cut;
        fileTimer=timer;
        sessionStart=start;
        sessionFreq=freq;
    }
    // Nothing left to do. The owner can end the session.
    bool idle() const {
        return !replaying && !on(replayEvent) && !on(recordEvent) && partStart<0 && !paused && marks.empty();
    }
    size_t liveBytes() const { return history.liveBytes(); }
    bool marked(Slot slot) const { return !marks.empty() && marks.front()==slot; }
    // Called on the same owner as append, before dispatching a deadline.
    // Reserve one transfer now, then wait for its exact NVENC completion.
    bool awaiting() const { return !marks.empty(); }
    std::string_view request(Slot slot, Slot count, Slot stamp, Slot origin, Slot frequency) {
        if (replayEvent && (!replaying || !on(replayEvent))) return "off";
        const auto active = submitted.load()-completed.load();
        std::string_view status = admission(slot,count,previous,active+marks.size());
        if (status != "accepted") return status;
        // Leave one slot for the next automatic segment while recording.
        if (partStart>=0 && active+marks.size()>=1) return "busy";
        if (failed) return "writer-failed";
        if (!history.hasReserve()) return "reserve";
        pending[acceptedCount++%2]={stamp,0,origin,frequency};
        marks.push_back(slot);
        previous = slot;
        return status;
    }
    void append(unsigned gen, Slot slot, const void* data, size_t n, Slot ready) {
        // Cut before adding the next IDR. No frame is shared between parts.
        if (recordEvent && slot%rate==0) {
            boundary(slot);
            switchReplay(slot);
        }
        history.append(gen,slot,data,n);
        if (slot%rate==0) spare=history.working();
        history.trim(8,spare);
        last=slot;
        lastReady=ready;
        if (marks.empty() || marks.front() != slot) return;
        const unsigned i = submitted.load();
        if (failed || i-completed.load() >= jobs.size())
            throw std::runtime_error("Replay output failed or queue full");
        jobs[i%jobs.size()] = history.snapshot(-1,replayStart);
        floors[i%2]=replayStart;
        part[i%2]=false;
        timing[i%2] = pending[serviced++%2];
        timing[i%2].ready = ready;
        ++submitted;
        available.release();
        marks.pop_front();
    }
    void finish() {
        if ((paused || partStart>=0) && split()) notice="PART_OFF";
        reportRecording();
        join();
        if (!marks.empty() || failed || completed.load()!=submitted.load())
            throw std::runtime_error("Incomplete replay output");
        printf("END %zu %zu\n",history.allocated(),history.liveBytes());
    }
};
}
