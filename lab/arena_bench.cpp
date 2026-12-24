#include "replay.h"
#include <cassert>
#include <chrono>
#include <cstdlib>
#include <iostream>
#include <new>
#include <optional>

static thread_local bool measuring;
static thread_local size_t allocations;

void* operator new(size_t n) {
    if (measuring) ++allocations;
    if (auto p = std::malloc(n ? n : 1)) return p;
    throw std::bad_alloc();
}
void operator delete(void* p) noexcept { std::free(p); }
void operator delete(void* p,size_t) noexcept { std::free(p); }
void* operator new[](size_t n) { return ::operator new(n); }
void operator delete[](void* p) noexcept { ::operator delete(p); }
void operator delete[](void* p,size_t) noexcept { ::operator delete(p); }

using namespace replay;
using Clock = std::chrono::steady_clock;

static void run(size_t page, unsigned rate) {
    History h(page);
    // Exact per-second payload. IDR is eight average frames, delta frames
    // divide the remainder evenly. No media is encoded in this arena test.
    const size_t bytes = rate*125000u, burst = bytes/15;
    std::vector<unsigned char> idr(burst,0x55), delta((bytes-burst)/119+1,0x55);
    const unsigned char key[]{0,0,1,103,0,0,1,104,0,0,1,101};
    const unsigned char slice[]{0,0,1,65};
    std::memcpy(idr.data(),key,sizeof key);
    std::memcpy(delta.data(),slice,sizeof slice);
    std::vector<double> us;
    us.reserve(1200);
    std::optional<Clip> first, second;
    size_t slack=0, pinned=0, spare=0;
    allocations=0;
    for (Slot i=0; i<96*120; ++i) {
        const auto k = static_cast<size_t>(i%120);
        const auto n = k ? ((bytes-burst)*k/119-(bytes-burst)*(k-1)/119) : burst;
        measuring=i>=75*120 && i<85*120;
        const auto before=Clock::now();
        h.append(0,i,k?delta.data():idr.data(),n);
        if (!k) spare=h.working();
        h.trim(8,spare);
        const auto after=Clock::now();
        if (measuring) us.push_back(std::chrono::duration<double,std::micro>(after-before).count());
        measuring=false;
        if (i==90*120-1) {
            first=h.snapshot();
            assert(first->first==3600 && first->bytes==bytes*60);
            slack=h.liveBytes()-first->bytes;
        }
        if (i==90*120+29) {
            second=h.snapshot();
            assert(second->first==3600 && second->last==10829);
            assert(second->bytes==61*bytes-(bytes-burst)+(bytes-burst)*29/119);
            assert(std::equal(first->pages.begin(),first->pages.end(),second->pages.begin()));
        }
        if (i==92*120-1) {
            pinned=h.liveBytes();
            assert(first->pages.front()->data[11]==101 && pinned<=pageBudget);
            first.reset();
            second.reset();
            assert(h.liveBytes()<pinned);
        }
    }
    std::sort(us.begin(),us.end());
    std::cout<<page<<","<<rate<<","<<slack<<","<<pinned<<","<<h.allocated()<<","
             <<allocations<<","<<us.at(us.size()*99/100-1)<<","<<us.back()<<std::endl;
    assert(allocations==0);
}
int main(){
    std::cout<<"page_bytes,mbps,slack_60s,pinned_live,allocated,steady_allocs,p99_us,max_us\n";
    for (auto rate:{30u,40u,60u}) for (size_t size:{65536u,262144u}) run(size,rate);
}
