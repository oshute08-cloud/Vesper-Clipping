#include "replay.h"
#include "pending_frames.h"
#include <cassert>
#include <fstream>
#include <iostream>
#include <optional>
#include <random>
#include <sstream>
#include <string>
#include <unordered_set>

using namespace replay;
using Bytes = std::vector<unsigned char>;

template<class F> void rejects(F action) {
    try { action(); }
    catch (const std::runtime_error&) { return; }
    throw std::logic_error("Expected rejection");
}

Bytes flatten(const Clip& clip) {
    Bytes bytes;
    for (const auto& page : clip.pages)
        bytes.insert(bytes.end(),page->data.get(),page->data.get()+page->used);
    assert(bytes.size()==clip.bytes);
    return bytes;
}

Bytes packet(Slot slot, unsigned gen) {
    Bytes data = slot%120 ? Bytes{0,0,1,65} : Bytes{0,0,1,103,0,0,1,104,0,0,1,101};
    data.resize(17+slot%43,static_cast<unsigned char>(gen+2));
    data.back() = static_cast<unsigned char>(slot);
    return data;
}

void exercise() {
    static_assert(canCatchUp(4,120) && canCatchUp(240,120) && !canCatchUp(241,120));
    static_assert(canCatchUp(60,30) && !canCatchUp(61,30));
    static_assert(canCatchUp(480,240) && !canCatchUp(481,240) && !canCatchUp(-1,240));
    History h(32,1000000,32);
    std::mt19937 rng(124);
    struct Check { Clip pin; Bytes expected; };
    std::deque<Check> pins;
    for (unsigned gen=0; gen<4; ++gen) {
        h.rearm(gen);
        rejects([&]{ h.snapshot(); });
        Bytes all;
        std::vector<size_t> offsets;
        for (Slot i=0; i<16000; ++i) {
            auto data = packet(i,gen);
            offsets.push_back(all.size());
            all.insert(all.end(),data.begin(),data.end());
            h.append(gen,i,data.data(),data.size());
            if (i==0 || i==118 || i==119 || i==120 || i==121 || i==7199 || i==7200 || i==7201 || i==7319 ||
                i==10799 || i==10829 || rng()%233==0) {
                if (pins.size()==2) pins.pop_front();
                auto clip = h.snapshot();
                const Slot first = std::max<Slot>(0,i+1-7200)/120*120;
                assert(clip.first==first && clip.last==i && clip.generation==gen);
                pins.push_back({std::move(clip),Bytes(all.begin()+offsets[first],all.end())});
                for (auto& check : pins) assert(flatten(check.pin)==check.expected);
                std::unordered_set<const Page*> unique;
                for (const auto& check:pins)
                    for (const auto& page:check.pin.pages) unique.insert(page.get());
                // The newest snapshot covers the entire visible range. Any
                // other live pages must belong to an older pinned range.
                assert(h.liveBytes()==32*unique.size());
                assert(h.liveBytes()<=h.allocated() && h.allocated()<=1000000);
            }
            if (!pins.empty() && rng()%431==0) pins.pop_front();
        }
    }
    pins.clear();
    h.rearm(4);
    assert(!h.liveBytes());
    auto key = packet(0,4);
    rejects([&]{ h.append(3,0,key.data(),key.size()); });
    rejects([&]{ h.append(4,1,key.data(),key.size()); });
    rejects([&]{ h.append(4,0,key.data()+8,key.size()-8); });
    History tight(32,64,33);
    tight.append(0,0,key.data(),key.size());
    rejects([&]{ tight.snapshot(); });
    History full(32,32,0);
    full.append(0,0,key.data(),key.size());
    auto pinned = full.snapshot();
    const auto delta = packet(1,0);
    rejects([&]{ full.append(0,1,delta.data(),delta.size()); });
    assert(flatten(pinned)==key);
    rejects([&]{ full.snapshot(); });
}

// Replay off keeps enough for a recording part, then frees the rest.
void switchable() {
    History h(32,1000000,32);
    auto feed = [&](Slot from, Slot to) {
        for (Slot i=from; i<to; ++i) {
            const auto data=packet(i,0);
            h.append(0,i,data.data(),data.size());
            h.trim(8,16);
        }
    };
    feed(0,7200);
    const size_t full=h.allocated();
    h.retain(11);
    feed(7200,9600);
    assert(h.snapshot().first==9600-11*120);
    assert(h.allocated()<full/3);
    assert(h.snapshot(8400).first==8400);
    h.retain(60);
    feed(9600,9840);
    // Replay resumed at 9600. Older groups exist only for the recording.
    const auto clip=h.snapshot(-1,9600);
    assert(clip.first==9600 && clip.last==9839);
    Bytes expected;
    for (Slot i=9600;i<9840;++i) { const auto d=packet(i,0); expected.insert(expected.end(),d.begin(),d.end()); }
    assert(flatten(clip)==expected);
    feed(9840,18000);
    assert(h.snapshot(-1,9600).first==10800);
}

// A slow save pins evicted pages. Release them afterwards, and never cycle
// allocations while the bitrate is steady.
void settles() {
    History h(32,1000000,32);
    size_t spare=0;
    auto feed = [&](Slot from, Slot to) {
        for (Slot i=from; i<to; ++i) {
            const auto data=packet(i,0);
            h.append(0,i,data.data(),data.size());
            if (i%120==0) spare=h.working();
            h.trim(8,spare);
        }
    };
    feed(0,9600);
    const size_t steady=h.allocated();
    auto pin=std::optional(h.snapshot());
    Bytes expected=flatten(*pin);
    feed(9600,12000);
    assert(h.allocated()>steady*5/4 && flatten(*pin)==expected);
    pin.reset();
    feed(12000,12600);
    assert(h.allocated()<=steady+16*32);
    const size_t settled=h.allocated();
    for (Slot i=12600;i<14400;++i) {
        feed(i,i+1);
        assert(h.allocated()+8*32>=settled && h.allocated()<=settled+8*32);
    }
}

// Optional input from the original 7200-frame M1 NVENC probe.
void fixture(const char* folder) {
    std::ifstream stream(std::string(folder)+"/native.h264",std::ios::binary);
    std::ifstream csv(std::string(folder)+"/encode.csv");
    std::string line;
    std::getline(csv,line);
    History small, large(262144);
    Bytes all;
    Slot index = 0;
    while (std::getline(csv,line)) {
        std::istringstream row(line);
        std::string field;
        for (int i=0; i<4; ++i) std::getline(row,field,',');
        Bytes data(std::stoul(field));
        if (!stream.read(reinterpret_cast<char*>(data.data()),data.size())) throw std::runtime_error("Short fixture");
        small.append(0,index,data.data(),data.size());
        large.append(0,index,data.data(),data.size());
        all.insert(all.end(),data.begin(),data.end());
        ++index;
    }
    assert(index==7200 && stream.peek()==EOF);
    assert(flatten(small.snapshot())==all && flatten(large.snapshot())==all);
    std::cout<<"payload "<<all.size()<<" pages64 "<<small.allocated()<<" pages256 "<<large.allocated()<<'\n';
}

void fakeDriver() {
    struct Input { bool mapped; unsigned generation, sequence; };
    std::array<Input,2> ring{};
    unsigned completed=0, generation=1;
    auto notify = [&](unsigned gen, unsigned seq) {
        auto& input=ring[seq%ring.size()];
        if (!canReclaim(input,generation,completed,gen,seq)) return false;
        input.mapped=false;
        ++completed;
        return true;
    };
    for (;generation<=64;++generation) {
        const unsigned first=completed;
        assert(!notify(generation,first));
        ring[0]={true,generation,first};
        ring[1]={true,generation,first+1};
        assert(!notify(generation,first+1));
        assert(!notify(generation-1,first));
        if (first) assert(!notify(generation-1,first-2));
        assert(notify(generation,first));
        assert(!notify(generation,first));
        assert(notify(generation,first+1));
        assert(!ring[0].mapped && !ring[1].mapped);
    }
    assert(completed==128);
}

int main(int argc, char** argv) {
    fakeDriver();
    // Real arrival pattern at slot 772. Two early future stamps surround
    // the timer wake. The previous texture and sample 655 must both survive.
    Inputs pending{};
    pending[1] = Pending{-60889,-100677,655};
    pending[2] = Pending{22452,-18250,656};
    assert(destination(pending,0,true,0,0)==2);
    pending[2] = Pending{-500,1,656};
    assert(destination(pending,0,true,0,0)==2);
    pending[2] = Pending{-500,-1,656};
    assert(destination(pending,0,false,0,0)==1);
    pending[2].reset();
    assert(destination(pending,0,false,0,0)==2);
    constexpr Slot frequency = 10000000;
    for (Slot k=0; k<14400; ++k) {
        const auto due = k*frequency/120;
        assert(coveringSlot(due,frequency)==k);
        assert(coveringSlot(due+1,frequency)==k+1);
        if (k) assert(coveringSlot(due-1,frequency)==k);
    }
    assert(coveringSlot(-1,frequency)==-1);
    assert(std::string(admission(-1,600,-1,0))=="warming");
    assert(std::string(admission(600,600,-1,0))=="ending");
    assert(std::string(admission(30,600,30,1))=="duplicate");
    assert(std::string(admission(31,600,30,1))=="accepted");
    assert(std::string(admission(32,600,31,2))=="busy");
    exercise();
    switchable();
    settles();
    if (argc==2) fixture(argv[1]);
    std::cout<<"Replay history checks passed\n";
}
