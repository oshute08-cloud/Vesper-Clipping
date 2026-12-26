#pragma once
#include <algorithm>
#include <cmath>
#include <stdexcept>

// The picture of a recording: 16:9, with this many pixels on its short side. A
// source that is clearly upright gets an upright one, so nothing of it is
// scaled down to fit a wide picture.
struct Canvas {
    int w=1920, h=1080;
    static Canvas of(int w,int h,int lines=1080) {
        const int longer=lines*16/9;
        return w>0 && w*5<h*4 ? Canvas{lines,longer} : Canvas{longer,lines};
    }
    // What the user chose, but no more than there is to see. A window can lack
    // a few lines for its title. Up to 1080 it is always as chosen.
    static int limit(int chosen,int there) {
        for (int lines : {2160,1440})
            if (chosen>=lines && there*11>=lines*10) return lines;
        return chosen==720 ? 720 : 1080;
    }
    bool upright() const { return h>w; }
    bool operator==(const Canvas& o) const { return w==o.w && h==o.h; }
};

// Shared by DWM preview, compute conversion and the odd-size video processor.
// Rectangles are half-open. Destination coordinates are on the canvas.
struct Framing {
    RECT source{}, target{};
    bool identity{};
    Framing(int w,int h,int mode=0,int zoom=100,int x=50,int y=50,Canvas canvas={}) {
        if (w<1 || h<1 || mode<0 || mode>2 || zoom<100 || zoom>300 ||
            x<0 || x>100 || y<0 || y>100) throw std::invalid_argument("Invalid framing");
        // Stretching evens out small differences, such as 16:10. An upright
        // window in a wide picture would become three times as wide, so it fits.
        if (mode==0 && (h>w)!=canvas.upright()) mode=1;
        double sx=double(canvas.w)/w, sy=double(canvas.h)/h;
        if (mode==1) sx=sy=std::min(sx,sy);
        if (mode==2) sx=sy=std::max(sx,sy);
        auto axis=[zoom](int size,int whole,double scale,int anchor,
                         LONG& a,LONG& b,LONG& c,LONG& d) {
            scale*=zoom/100.0;
            auto visible=std::clamp(std::lround(whole/scale),1L,LONG(size));
            LONG extent=std::clamp(std::lround(size*scale/2)*2,2L,LONG(whole));
            a=std::lround((size-visible)*(anchor/100.0));
            b=a+visible;
            c=std::lround((whole-extent)*(anchor/200.0))*2;
            d=c+extent;
        };
        axis(w,canvas.w,sx,x,source.left,source.right,target.left,target.right);
        axis(h,canvas.h,sy,y,source.top,source.bottom,target.top,target.bottom);
        identity=source.right-source.left==w && source.bottom-source.top==h &&
                 target.right-target.left==canvas.w && target.bottom-target.top==canvas.h;
    }
};
