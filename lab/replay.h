#pragma once
#include <algorithm>
#include <cstdint>
#include <cstring>
#include <deque>
#include <memory>
#include <stdexcept>
#include <vector>

namespace replay {
using Slot = int64_t;
constexpr size_t reserveBytes = 32000000;
constexpr size_t pageBudget = 480000000; // leave 32 MB outside payload for tables and staging
constexpr unsigned fps = 120;

// First output deadline at or after the QPC mark, using the same integer
// clock as DeadlinePicker. Inputs are bounded by the 120-second lab session.
inline Slot coveringSlot(Slot elapsed, Slot frequency) {
    if (elapsed < 0 || frequency <= 0) return -1;
    return (elapsed*fps + frequency-1)/frequency;
}

inline const char* admission(Slot slot, Slot count, Slot previous, size_t outstanding) {
    if (slot < 0) return "warming";
    if (slot >= count) return "ending";
    if (slot <= previous) return "duplicate";
    if (outstanding >= 2) return "busy";
    return "accepted";
}

struct Page {
    std::unique_ptr<unsigned char[]> data;
    size_t used = 0;
    explicit Page(size_t size) : data(new unsigned char[size]) {}
};
struct Clip {
    unsigned generation;
    Slot first, last;
    size_t bytes;
    std::vector<std::shared_ptr<const Page>> pages;
};

// Input contract: one complete Annex B access unit per NVENC completion,
// closed GOP, no reordering. Never infer random access from a timer.
inline bool randomAccess(const unsigned char* data, size_t n) {
    bool sps = false, pps = false, idr = false, delta = false;
    for (size_t i = 0; i+3 < n; ++i) {
        if (data[i] || data[i+1] || data[i+2] != 1) continue;
        const unsigned header = data[i+3];
        if (header & 128) throw std::runtime_error("Invalid NAL header");
        switch (header & 31) {
        case 7: sps = true; pps = false; break;
        case 8: pps = sps; break;
        case 5:
            if (!pps) throw std::runtime_error("IDR without SPS/PPS");
            idr = true;
            break;
        case 1: delta = true; break;
        }
        i += 3;
    }
    if (idr == delta) throw std::runtime_error("Invalid coded access unit");
    return idr;
}

class History {
    struct Group {
        Slot first;
        std::vector<std::shared_ptr<Page>> pages;
        size_t bytes{};
        bool sealed{};
    };
    const size_t pageSize, limit, reserve;
    std::deque<std::shared_ptr<Page>> retired;
    std::deque<Group> groups;
    size_t pageCount{};
    unsigned generation{};
    Slot next{};

    // Only the producer acquires pages. Readers only relinquish references.
    // A sole retired reference means no visible GOP or writer owns it.
    std::shared_ptr<Page> acquire() {
        for (size_t i = retired.size(); i; --i) {
            auto page = std::move(retired.front());
            retired.pop_front();
            if (page.use_count() == 1) {
                page->used = 0;
                return page;
            }
            retired.push_back(std::move(page));
        }
        if (pageCount == limit) throw std::runtime_error("Replay page budget exhausted");
        auto page = std::make_shared<Page>(pageSize);
        ++pageCount;
        return page;
    }
    void retire() {
        for (auto& page : groups.front().pages) retired.push_back(std::move(page));
        groups.pop_front();
    }
public:
    explicit History(size_t size = 65536, size_t cap = pageBudget, size_t margin = reserveBytes)
        : pageSize(size), limit(size ? cap/size : 0), reserve(margin) {
        if (!limit) throw std::invalid_argument("Invalid page budget");
    }
    size_t liveBytes() const {
        return pageSize * (pageCount-std::count_if(retired.begin(),retired.end(),
            [](const auto& p){ return p.use_count() == 1; }));
    }
    size_t allocated() const { return pageCount*pageSize; }
    void rearm(unsigned gen) {
        while (!groups.empty()) retire();
        next = 0;
        generation = gen;
    }
    void append(unsigned gen, Slot slot, const void* packet, size_t n) {
        const auto* data = static_cast<const unsigned char*>(packet);
        if (gen != generation || slot != next || !data || !n || n > 16777216)
            throw std::runtime_error("Invalid replay generation, slot or size");
        const bool key = randomAccess(data,n);
        if (key != (slot%fps == 0)) throw std::runtime_error("Unexpected random access cadence");
        const Slot cutoff = slot+1-60*fps;
        while (groups.size() > 1 && groups[1].first <= cutoff) retire();
        if (key) groups.push_back(Group{slot,{}});
        auto& g = groups.back();
        try {
            while (n) {
                if (g.sealed || g.pages.empty() || g.pages.back()->used == pageSize) {
                    g.pages.push_back(acquire());
                    g.sealed = false;
                }
                auto& p = *g.pages.back();
                const size_t take = std::min(n,pageSize-p.used);
                std::memcpy(p.data.get()+p.used,data,take);
                p.used += take;
                g.bytes += take;
                n -= take;
                data += take;
            }
        } catch (...) {
            rearm(generation); // never expose an incomplete access unit
            throw;
        }
        ++next;
    }
    bool hasReserve() const { return limit*pageSize-liveBytes() >= reserve; }
    Clip snapshot() {
        if (groups.empty()) throw std::runtime_error("Empty replay");
        if (!hasReserve()) throw std::runtime_error("Producer reserve protected");
        Clip clip{generation,groups.front().first,next-1,0,{}};
        size_t pages = 0;
        for (const auto& g : groups) pages += g.pages.size();
        clip.pages.reserve(pages);
        for (const auto& g : groups) {
            clip.bytes += g.bytes;
            clip.pages.insert(clip.pages.end(),g.pages.begin(),g.pages.end());
        }
        groups.back().sealed = true;
        return clip;
    }
};
}
