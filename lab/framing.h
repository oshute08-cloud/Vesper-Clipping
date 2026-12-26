#pragma once
#include <algorithm>
#include <cmath>
#include <stdexcept>

// Shared by DWM preview, compute conversion and the odd-size video processor.
// Rectangles are half-open. Destination coordinates are always on the 1080p canvas.
struct Framing {
    RECT source{}, target{};
    bool identity{};
    Framing(int w,int h,int mode=0,int zoom=100,int x=50,int y=50) {
        if (w<1 || h<1 || mode<0 || mode>2 || zoom<100 || zoom>300 ||
            x<0 || x>100 || y<0 || y>100) throw std::invalid_argument("Invalid framing");
        // Stretching evens out small differences, such as 16:10. An upright
        // window or screen would become three times as wide, so it fits.
        if (mode==0 && h>w) mode=1;
        double sx=1920.0/w, sy=1080.0/h;
        if (mode==1) sx=sy=std::min(sx,sy);
        if (mode==2) sx=sy=std::max(sx,sy);
        auto axis=[zoom](int size,int canvas,double scale,int anchor,
                         LONG& a,LONG& b,LONG& c,LONG& d) {
            scale*=zoom/100.0;
            auto visible=std::clamp(std::lround(canvas/scale),1L,LONG(size));
            LONG extent=std::clamp(std::lround(size*scale/2)*2,2L,LONG(canvas));
            a=std::lround((size-visible)*(anchor/100.0));
            b=a+visible;
            c=std::lround((canvas-extent)*(anchor/200.0))*2;
            d=c+extent;
        };
        axis(w,1920,sx,x,source.left,source.right,target.left,target.right);
        axis(h,1080,sy,y,source.top,source.bottom,target.top,target.bottom);
        identity=source.right-source.left==w && source.bottom-source.top==h &&
                 target.right-target.left==1920 && target.bottom-target.top==1080;
    }
};
