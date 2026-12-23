#pragma once
#include <algorithm>
#include <array>
#include <cmath>
#include <cstdint>
#include <vector>

// One clock per WASAPI client. QPC timestamps are in 100 ns units and
// device positions are input frames. Never carry a fit over a missing packet.
class AudioClock {
    struct Point { uint64_t device; double shared; };
    std::array<Point, 32> window{};
    size_t next{}, used{};
    uint64_t expected{}, output{};
    bool anchored{}, interpolating{}, positioned{};
    double ratio{1}, phase{};
    int16_t previous[2]{};
    unsigned ramp{};
    std::vector<int16_t> scratch;
    void observe(uint64_t position, double stamp) {
        if (used && stamp-window[(next+31)%32].shared<12000) return;
        window[next]={position,stamp};
        next=(next+1)%32;
        used=std::min(used+1,window.size());
        if (used<9) return;
        // Centred regression avoids subtracting squared absolute QPC values.
        double x=0,y=0,xx=0,xy=0;
        for (size_t i=0;i<used;++i) {
            double a=double(position-window[i].device), b=stamp-window[i].shared;
            x+=a; y+=b; xx+=a*a; xy+=a*b;
        }
        double variance=used*xx-x*x;
        if (variance<=0) return;
        double slope=(used*xy-x*y)/variance;
        if (std::abs(slope-1)<0.001) ratio+=0.25*(slope-ratio);
    }
public:
    AudioClock() { scratch.reserve(48002*2); }
    int64_t ppm() const { return std::llround((ratio-1)*1e6); }

    UINT32 align(std::vector<int16_t>& pcm,UINT32 frames,UINT64 position,
                 UINT64& qpc,DWORD& flags) {
        if (!qpc || (flags&AUDCLNT_BUFFERFLAGS_TIMESTAMP_ERROR)) {
            anchored=false;
            return frames;
        }
        double stamp=double(qpc)*0.0048;
        // Process loopback sometimes reports a fixed zero device position.
        bool reset=!anchored || (flags&AUDCLNT_BUFFERFLAGS_DATA_DISCONTINUITY) ||
            ((position || positioned) && position!=expected) || std::abs(stamp-double(output))>240;
        if (reset) {
            flags|=AUDCLNT_BUFFERFLAGS_DATA_DISCONTINUITY;
            next=used=0;
            output=uint64_t(std::llround(stamp));
            ratio=1;
            phase=0;
            interpolating=false;
            ramp=240;
            previous[0]=previous[1]=0;
            anchored=true;
        }
        positioned=position!=0;
        if (position) observe(position,stamp);
        expected=position+frames;
        double error=stamp-double(output);
        // Limit the rate change to 250 ppm. Phase feedback also works for
        // sources without a device position. Ignore sub-sample timestamp noise.
        double correction=std::clamp(ratio-1+(std::abs(error)>1 ? error/96000.0 : 0.0),
                                     -0.00025,0.00025);
        qpc=(output*625+1)/3;
        UINT32 count=frames;
        int16_t tail[]={pcm[2*frames-2],pcm[2*frames-1]};
        if (!interpolating && correction!=0) {
            phase=1;
            interpolating=true;
        }
        if (interpolating) {
            scratch.clear();
            // The interpolation cursor carries across packet boundaries.
            // Its left neighbour can belong to the preceding block.
            while (phase<double(frames)) {
                auto j=static_cast<UINT32>(phase);
                double fraction=phase-j;
                for (unsigned c=0;c<2;++c) {
                    int a=j ? pcm[2*(j-1)+c] : previous[c];
                    int b=pcm[2*j+c];
                    scratch.push_back(int16_t(std::lround(a+(b-a)*fraction)));
                }
                phase+=1.0/(1.0+correction);
            }
            phase-=frames;
            count=UINT32(scratch.size()/2);
            std::copy(scratch.begin(),scratch.end(),pcm.begin());
        }
        previous[0]=tail[0]; previous[1]=tail[1];
        for (UINT32 i=0;i<count && ramp;++i,--ramp)
            for (unsigned c=0;c<2;++c)
                pcm[2*i+c]=int16_t(int(pcm[2*i+c])*int(240-ramp)/240);
        output+=count;
        return count;
    }
};
