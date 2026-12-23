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
#include <thread>

namespace replay {
// Two leases total, including the active write. No disk or pipe I/O in append.
// The lab supervisor reads ASCII range headers, then exactly 'bytes' of H.264.
class Pipe {
    History history;
    std::deque<Slot> marks;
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
            bool ok = !failed && fprintf(stdout,"CLIP %lld %lld %zu\n",
                job->first,job->last,job->bytes) > 0;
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
    explicit Pipe(std::wstring_view spec, Slot count) {
        while (!spec.empty()) {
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
        if (marks.empty() || spec.empty() || _setmode(_fileno(stdout),_O_BINARY) == -1)
            throw std::invalid_argument("Missing replay marks or output");
        worker = std::thread([this]{ drain(); });
    }
    ~Pipe() { join(); }
    void append(unsigned gen, Slot slot, const void* data, size_t n) {
        history.append(gen,slot,data,n);
        if (marks.empty() || marks.front() != slot) return;
        const unsigned i = submitted.load();
        if (failed || i-completed.load() >= jobs.size())
            throw std::runtime_error("Replay output failed or queue full");
        jobs[i%jobs.size()] = history.snapshot();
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
