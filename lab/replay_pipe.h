#pragma once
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
                ? fprintf(stdout,"LIVE %lld %lld %zu %lld %lld %lld %lld\n",
                    job->first,job->last,job->bytes,t.mark,t.ready,t.origin,t.frequency)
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
    explicit Pipe(std::wstring_view spec, Slot count, unsigned hz=fps, unsigned length=60)
        : history(65536,pageBudget,reserveBytes,hz,length), continuous(count==0), rate(hz) {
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
    size_t liveBytes() const { return history.liveBytes(); }
    bool marked(Slot slot) const { return !marks.empty() && marks.front()==slot; }
    // Called on the same owner as append, before dispatching a deadline.
    // Reserve one transfer now, then wait for its exact NVENC completion.
    bool awaiting() const { return !marks.empty(); }
    std::string_view request(Slot slot, Slot count, Slot stamp, Slot origin, Slot frequency) {
        const auto active = submitted.load()-completed.load();
        std::string_view status = admission(slot,count,previous,active+marks.size());
        if (status != "accepted") return status;
        if (failed) return "writer-failed";
        if (!history.hasReserve()) return "reserve";
        pending[(submitted.load()+marks.size())%2]={stamp,0,origin,frequency};
        marks.push_back(slot);
        previous = slot;
        return status;
    }
    void append(unsigned gen, Slot slot, const void* data, size_t n, Slot ready) {
        history.append(gen,slot,data,n);
        if (marks.empty() || marks.front() != slot) return;
        const unsigned i = submitted.load();
        if (failed || i-completed.load() >= jobs.size())
            throw std::runtime_error("Replay output failed or queue full");
        jobs[i%jobs.size()] = history.snapshot();
        timing[i%2] = pending[i%2];
        timing[i%2].ready = ready;
        ++submitted;
        available.release();
        marks.pop_front();
    }
    void finish() {
        join();
        if (!marks.empty() || failed || completed.load()!=submitted.load())
            throw std::runtime_error("Incomplete replay output");
        printf("END %zu %zu\n",history.allocated(),history.liveBytes());
    }
};
}
