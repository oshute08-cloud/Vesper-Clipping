#pragma once
#include <algorithm>
#include <array>
#include <cstdint>
#include <cstring>
#include <deque>
#include <memory>
#include <stdexcept>
#include <vector>

namespace replay {
using Slot = int64_t;
constexpr size_t reserveBytes = 32000000;
// Decimal cap includes page slack. Leave 8 MB outside the pool for bounded
// metadata and pipe staging. The 32 MB producer reserve is inside this limit.
constexpr size_t pageBudget = 512000000-8000000;
// Longer or finer replays get what they need: the pictures, some slack for
// pages that are not full, and the same reserve.
constexpr size_t budgetFor(unsigned mbps, unsigned seconds) {
    const size_t pictures = size_t(mbps)*seconds*125000;
    return std::max(pageBudget, pictures+pictures/16+reserveBytes);
}
constexpr unsigned fps = 120;

// Only the owner thread can reclaim a mapped input, in submission order.
template<class Input>
bool canReclaim(const Input& input, unsigned generation, unsigned completed,
                unsigned gen, unsigned seq) {
    return seq == completed && input.mapped && gen == generation &&
           input.generation == gen && input.sequence == seq;
}

// First output deadline at or after the QPC mark, using the same integer
// clock as DeadlinePicker.
inline Slot coveringSlot(Slot elapsed, Slot frequency, unsigned rate=fps) {
    if (elapsed < 0 || frequency <= 0) return -1;
    return (elapsed*rate + frequency-1)/frequency;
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
    const unsigned rate;
    unsigned seconds;
    struct Group {
        Slot first;
        std::vector<std::shared_ptr<Page>> pages;
        size_t bytes{};
        bool sealed{};
    };
    const size_t pageSize, limit, reserve;
    std::vector<std::shared_ptr<Page>> retired;
    // Up to two minutes and one extra closed GOP.
    std::array<Group,121> groups{};
    size_t head{}, visible{};
    Group& group(size_t i) { return groups[(head+i)%groups.size()]; }
    size_t pageCount{};
    unsigned generation{};
    Slot next{};

    // Only the producer acquires pages. Readers only relinquish references.
    // A sole retired reference means no visible GOP or writer owns it.
    std::shared_ptr<Page> acquire() {
        for (size_t i = retired.size(); i; --i) {
            if (retired[i-1].use_count() == 1) {
                auto page=std::move(retired[i-1]);
                if (i!=retired.size()) retired[i-1]=std::move(retired.back());
                retired.pop_back();
                page->used = 0;
                return page;
            }
        }
        if (pageCount == limit) throw std::runtime_error("Replay page budget exhausted");
        auto page = std::make_shared<Page>(pageSize);
        ++pageCount;
        return page;
    }
    void retire() {
        auto& g=group(0);
        for (auto& page : g.pages) retired.push_back(std::move(page));
        g.pages.clear();
        g.bytes=0;
        g.sealed=false;
        // Hand the grown page list to the next group. A slot which has never
        // been used would otherwise grow one on the capture thread.
        auto& fresh=group(visible%groups.size());
        if (fresh.pages.capacity()<g.pages.capacity()) fresh.pages.swap(g.pages);
        head=(head+1)%groups.size();
        --visible;
    }
public:
    explicit History(size_t size = 65536, size_t cap = pageBudget, size_t margin = reserveBytes,
                     unsigned hz = fps, unsigned length = 60)
        : rate(hz), seconds(length), pageSize(size), limit(size ? cap/size : 0), reserve(margin) {
        if (!limit) throw std::invalid_argument("Invalid page budget");
        retired.reserve(limit);
    }
    size_t liveBytes() const {
        return pageSize * (pageCount-std::count_if(retired.begin(),retired.end(),
            [](const auto& p){ return p.use_count() == 1; }));
    }
    size_t allocated() const { return pageCount*pageSize; }
    void rearm(unsigned gen) {
        while (visible) retire();
        next = 0;
        generation = gen;
    }
    void append(unsigned gen, Slot slot, const void* packet, size_t n) {
        const auto* data = static_cast<const unsigned char*>(packet);
        if (gen != generation || slot != next || !data || !n || n > 16777216)
            throw std::runtime_error("Invalid replay generation, slot or size");
        const bool key = randomAccess(data,n);
        if (key != (slot%rate == 0)) throw std::runtime_error("Unexpected random access cadence");
        const Slot cutoff = slot+1-seconds*rate;
        while (visible > 1 && group(1).first <= cutoff) retire();
        if (key) {
            if (visible==groups.size()) throw std::runtime_error("GOP index full");
            group(visible++).first=slot;
        }
        auto& g = group(visible-1);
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
    // Shorten or restore the retained range. Groups retire on later appends.
    void retain(unsigned length) { seconds=length; }
    // Enough for the next GOP to reuse what the last one released. Anything
    // above that is left over from a save, a burst or a longer history.
    size_t working() const {
        size_t most=0;
        for (size_t i=0;i<visible;++i)
            most=std::max(most,groups[(head+i)%groups.size()].pages.size());
        return most+8;
    }
    // Return spare pages to Windows a few at a time, keeping some for reuse.
    void trim(size_t count, size_t spare) {
        for (size_t i=retired.size(); i && count && retired.size()>spare; --i) {
            if (retired[i-1].use_count()!=1) continue;
            if (i!=retired.size()) std::swap(retired[i-1],retired.back());
            retired.pop_back();
            --pageCount;
            --count;
        }
    }
    bool hasReserve() const { return limit*pageSize-liveBytes() >= reserve; }
    // 'from' must be an exact boundary. 'since' only hides earlier groups.
    Clip snapshot(Slot from = -1, Slot since = 0) {
        if (!visible) throw std::runtime_error("Empty replay");
        if (!hasReserve()) throw std::runtime_error("Producer reserve protected");
        size_t begin=0;
        if (from>=0) {
            while (begin<visible && group(begin).first<from) ++begin;
            if (begin==visible || group(begin).first!=from)
                throw std::runtime_error("Recording boundary expired");
        }
        while (begin+1<visible && group(begin).first<since) ++begin;
        Clip clip{generation,group(begin).first,next-1,0,{}};
        size_t pages = 0;
        for (size_t i=begin;i<visible;++i) pages += group(i).pages.size();
        clip.pages.reserve(pages);
        for (size_t i=begin;i<visible;++i) {
            const auto& g=group(i);
            clip.bytes += g.bytes;
            clip.pages.insert(clip.pages.end(),g.pages.begin(),g.pages.end());
        }
        group(visible-1).sealed = true;
        return clip;
    }
};
}
