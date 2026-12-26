#pragma once
// Compute shaders for enhance.cpp. Flow is in full-size source pixels.
static const char kShaders[] = R"HLSL(
cbuffer Args : register(b0) {
    float2 SourceSize, OutSize;
    float4 Crop;              // left, top, width, height in source pixels
    float2 LevelSize, CoarseSize;
    float First, Step; int Count; float Total;
    float Sharpen; int HasLut; int Level; float Noise;
};
SamplerState Smooth : register(s0);

static const float3x3 ToRgb = {1, 0, 1.5748, 1, -.1873, -.4681, 1, 1.8556, 0};
float luma(float3 c) { return dot(c, float3(.2126, .7152, .0722)); }
float3 light(float3 c) { return pow(saturate(c), 2.2); }
float3 code(float3 c) { return pow(saturate(c), 1/2.2); }

Texture2D<float> InY : register(t0);
Texture2D<float2> InC : register(t1);
RWTexture2D<float4> OutColor : register(u0);
RWTexture2D<float> OutLuma : register(u1);

[numthreads(8,8,1)] void Load(uint3 id : SV_DispatchThreadID) {
    float y = (InY[id.xy]*255-16)/219;
    // Colour samples sit on the left column of each pair.
    float2 c = (InC.SampleLevel(Smooth, float2(id.x+1, id.y+.5)/SourceSize, 0)*255-128)/224;
    OutColor[id.xy] = float4(mul(ToRgb, float3(y, c.x, c.y)), 1);
}
Texture2D<float4> Color0 : register(t0);
[numthreads(8,8,1)] void Half(uint3 id : SV_DispatchThreadID) {
    OutLuma[id.xy] = luma(Color0.SampleLevel(Smooth, (id.xy+.5)/LevelSize, 0).rgb);
}
Texture2D<float> LumaIn : register(t0);
[numthreads(8,8,1)] void Shrink(uint3 id : SV_DispatchThreadID) {
    OutLuma[id.xy] = LumaIn.SampleLevel(Smooth, (id.xy+.5)/LevelSize, 0);
}

// Block matching from the smallest level up. One vector for 4 x 4 pixels.
Texture2D<float> LumaA : register(t0);
Texture2D<float> LumaB : register(t1);
Texture2D<float2> Coarse : register(t2);
Texture2D<float2> Before : register(t3);
RWTexture2D<float2> OutFlow : register(u0);

float differ(float2 at, float2 move) {
    float sum = 0;
    [loop] for (int y = 0; y < 8; y++) [loop] for (int x = 0; x < 8; x++) {
        float2 p = at+float2(x-3.5, y-3.5);
        sum += abs(LumaA.SampleLevel(Smooth, p/LevelSize, 0)-LumaB.SampleLevel(Smooth, (p+move)/LevelSize, 0));
    }
    return sum/64;
}
[numthreads(8,8,1)] void Match(uint3 id : SV_DispatchThreadID) {
    float2 at = id.xy*4+2;
    float scale = SourceSize.x/LevelSize.x;   // level pixel to source pixel
    float2 best = 0;
    float least = differ(at, 0)*.94;          // still parts such as the HUD win a tie
    if (Level == 5) {
        [loop] for (int y = -5; y <= 5; y++) [loop] for (int x = -7; x <= 7; x++) {
            float cost = differ(at, float2(x, y))+.0004*length(float2(x, y));
            if (cost < least) { least = cost; best = float2(x, y); }
        }
    } else {
        static const int2 Near[5] = {int2(0,0), int2(-1,-1), int2(1,-1), int2(-1,1), int2(1,1)};
        [loop] for (int i = 0; i < 6; i++) {
            float2 guess = i < 5
                ? Coarse[clamp(int2(id.xy/2)+Near[min(i, 4)], 0, int2(CoarseSize)-1)]/scale
                : Before[min(id.xy, uint2((LevelSize+3)/4)-1)]/scale;
            float cost = differ(at, guess);
            if (cost < least) { least = cost; best = guess; }
        }
    }
    float reach = Level == 0 ? .5 : 1;
    int rounds = Level == 0 ? 3 : 2;
    [loop] for (int r = 0; r < rounds; r++) {
        float2 middle = best;
        [loop] for (int k = 0; k < 8; k++) {
            static const float2 Way[8] = {float2(1,0), float2(-1,0), float2(0,1), float2(0,-1),
                                          float2(1,1), float2(-1,1), float2(1,-1), float2(-1,-1)};
            float2 guess = middle+Way[k]*reach;
            float cost = differ(at, guess)+.0002;
            if (cost < least) { least = cost; best = guess; }
        }
        reach *= .5;
    }
    OutFlow[id.xy] = best*scale;
}
// Replace a stray vector with the one its neighbours agree on most.
Texture2D<float2> Rough : register(t0);
[numthreads(8,8,1)] void Settle(uint3 id : SV_DispatchThreadID) {
    float2 v[9];
    int i, j;
    [unroll] for (i = 0; i < 9; i++) v[i] = Rough[clamp(int2(id.xy)+int2(i%3-1, i/3-1), 0, int2(CoarseSize)-1)];
    float2 best = v[4];
    float least = 1e9;
    [unroll] for (i = 0; i < 9; i++) {
        float sum = i == 4 ? -1 : 0;
        [unroll] for (j = 0; j < 9; j++) sum += length(v[i]-v[j]);
        if (sum < least) { least = sum; best = v[i]; }
    }
    OutFlow[id.xy] = best;
}
// Choose the vector of a nearby block for each pixel, so edges stay sharp.
Texture2D<float2> Blocks : register(t2);
float differ_small(float2 at, float2 move) {
    static const float2 Spots[13] = {float2(0,0), float2(1,0), float2(-1,0), float2(0,1), float2(0,-1),
        float2(1,1), float2(-1,1), float2(1,-1), float2(-1,-1), float2(2,0), float2(-2,0), float2(0,2), float2(0,-2)};
    float sum = 0;
    [loop] for (int i = 0; i < 13; i++) {
        float2 p = at+Spots[i];
        sum += abs(LumaA.SampleLevel(Smooth, p/LevelSize, 0)-LumaB.SampleLevel(Smooth, (p+move)/LevelSize, 0));
    }
    return sum/13;
}
[numthreads(8,8,1)] void Refine(uint3 id : SV_DispatchThreadID) {
    float2 at = id.xy+.5;
    float2 best = 0;
    float least = differ_small(at, 0)*.9;
    int2 home = int2(id.xy/4);
    int2 side = (id.xy%4) >= 2 ? 1 : -1;
    [loop] for (int i = 0; i < 4; i++) {
        float2 guess = Blocks[clamp(home+int2(i&1, i>>1)*side, 0, int2(CoarseSize)-1)];
        float cost = differ_small(at, guess*.5)+(i ? .0015 : 0);
        if (cost < least) { least = cost; best = guess; }
    }
    OutFlow[id.xy] = best;
}

// Add moments between two frames to the open shutter, in linear light.
Texture2D<float4> ColorA : register(t0);
Texture2D<float4> ColorB : register(t1);
Texture2D<float2> Forward : register(t2);
Texture2D<float2> Backward : register(t3);
// Reading a texture back while writing to it needs newer graphics cards.
RWStructuredBuffer<float4> Sum : register(u0);
uint place(uint2 p) { return p.y*uint(SourceSize.x)+p.x; }

float2 ahead(float2 p) { return Forward[clamp(int2(p*.5), 0, int2(SourceSize*.5)-1)]; }
float2 behind(float2 p) { return -Backward[clamp(int2(p*.5), 0, int2(SourceSize*.5)-1)]; }
float same(float2 a, float2 b) {
    float2 d = a-b;
    return exp(-dot(d, d)/(4+.02*dot(b, b)));
}
[numthreads(8,8,1)] void Expose(uint3 id : SV_DispatchThreadID) {
    float2 p = id.xy+.5;
    float2 early = ahead(p), late = behind(p);
    float jitter = frac(52.9829189*frac(dot(float2(id.xy), float2(.06711056, .00583715))))-.5;
    float3 sum = 0;
    [loop] for (int i = 0; i < Count; i++) {
        // Moving each pixel's moments a little hides separate steps.
        float t = saturate(First+(i+.5+jitter*(Count > 1))*Step);
        float2 move = t < .5 ? early : late;
        float2 a = p-t*move, b = p+(1-t)*move;
        float3 from = ColorA.SampleLevel(Smooth, a/SourceSize, 0).rgb;
        float3 to = ColorB.SampleLevel(Smooth, b/SourceSize, 0).rgb;
        // The path of what is seen here must not lead over something that
        // moves another way, such as still letters over a moving street.
        float ga = same(ahead(a), move), gb = same(behind(b), move);
        float wa = (1-t)*(ga+.02), wb = t*(gb+.02);
        float lost = saturate((abs(luma(from)-luma(to))-.14)*5);
        float trust = smoothstep(.3, .8, max(ga, gb))*(1-lost);
        sum += trust*light(lerp(to, from, wa/(wa+wb)));
        // Where that is so, the light of both pictures adds up as it is.
        if (trust < 1) sum += (1-trust)*lerp(light(ColorA[id.xy].rgb), light(ColorB[id.xy].rgb), t);
    }
    if (all(id.xy < uint2(SourceSize))) Sum[place(id.xy)] += float4(sum, Count);
}

StructuredBuffer<float4> Exposed : register(t0);
[numthreads(8,8,1)] void Develop(uint3 id : SV_DispatchThreadID) {
    float4 c = Exposed[place(id.xy)];
    OutColor[id.xy] = float4(code(c.rgb/max(c.a, 1e-4)), 1);
}

// Limited-range 4:2:0 for the video processor and the encoder.
RWTexture2D<float> PlaneY : register(u0);
RWTexture2D<float2> PlaneC : register(u1);
Texture2D<float4> Finished : register(t0);
float dither(uint2 p) { return (frac(52.9829189*frac(dot(float2(p), float2(.06711056, .00583715))))-.5)*Noise; }
[numthreads(8,8,1)] void Pack(uint3 id : SV_DispatchThreadID) {
    float3 c = saturate(Finished[id.xy].rgb);
    PlaneY[id.xy] = (16+219*luma(c)+dither(id.xy))/255;
}
[numthreads(8,8,1)] void PackColor(uint3 id : SV_DispatchThreadID) {
    int2 p = id.xy*2;
    int2 most = int2(OutSize)-1;
    float3 c = 0;
    [unroll] for (int y = 0; y < 2; y++) [unroll] for (int x = -1; x < 2; x++)
        c += saturate(Finished[clamp(p+int2(x, y), 0, most)].rgb)*(x ? .125 : .25);
    float l = luma(c);
    PlaneC[id.xy] = (128+224*float2((c.b-l)/1.8556, (c.r-l)/1.5748)+dither(id.xy+7))/255;
}

// From an ordinary picture to HDR. The driver's RTX Video gives PQ in BT.2020.
// `Count` is one without it, and then lights are lifted by Vesper's own way.
// The result is HLG for a screen of 1000 nits, as phones record it.
Texture2D<float4> Shown : register(t0);
RWTexture2D<float4> TallOut : register(u0);
static const float3 Weight2020 = {.2627, .678, .0593};
float most(float3 c) { return max(c.r, max(c.g, c.b)); }
float3 shown(int2 p) { return Shown[clamp(p, 0, int2(OutSize)-1)+int2(0, int(First))].rgb; }

// Vesper's own way looks at blocks first. `Level` is their side in pixels and
// `LevelSize` their number. For each: how much of it is bright, its light, how
// much hard edge of something bright it has.
[numthreads(8,8,1)] void Survey(uint3 id : SV_DispatchThreadID) {
    float bright = 0, all = 0, hard = 0;
    const int2 from = int2(id.xy)*Level;
    [loop] for (int y = 0; y < 4; y++) [loop] for (int x = 0; x < 4; x++) {
        int2 p = from+int2(x, y)*Level/4;
        float3 c = shown(p);
        float m = most(c);
        bright += smoothstep(.7, .95, m)/16;
        all += luma(c)/16;
        // Two pixels apart. A light glows into the dark, letters do not.
        float a = most(shown(p+int2(2, 0))), b = most(shown(p+int2(0, 2)));
        hard += (smoothstep(.35, .6, abs(a-m))*smoothstep(.7, .9, max(a, m))
                +smoothstep(.35, .6, abs(b-m))*smoothstep(.7, .9, max(b, m)))/32;
    }
    OutColor[id.xy] = float4(bright, all, hard, 0);
}
Texture2D<float4> Now : register(t0);
Texture2D<float4> Last : register(t1);
Texture2D<float4> Held : register(t2);
int2 inside(int2 p) { return clamp(p, 0, int2(LevelSize)-1); }
// Spread over what is near, one direction after the other. The fourth number
// is how much the light changes there.
[numthreads(8,8,1)] void Spread(uint3 id : SV_DispatchThreadID) {
    float4 sum = 0;
    float weight = 0;
    [loop] for (int i = -9; i <= 9; i++) {
        int2 p = inside(int2(id.xy)+(int(Total) ? int2(0, 2*i) : int2(2*i, 0)));
        float4 v = Now[p];
        if (!int(Total)) v.w = smoothstep(.006, .03, abs(v.y-Last[p].y));
        float w = exp(-i*i/32.);
        sum += v*w;
        weight += w;
    }
    OutColor[id.xy] = sum/weight;
}
// What stands still while everything around it moves belongs to the screen and
// not to the world: a score, a map, names. `Noise` is one after a cut, and
// `Step` tells how surely the whole view moves.
Texture2D<float4> Near : register(t3);
[numthreads(8,8,1)] void Judge(uint3 id : SV_DispatchThreadID) {
    float4 now = Now[id.xy], near = Near[id.xy];
    float held = Held[id.xy].x;
    // Many hard edges on little area look like letters, before anything moves.
    float letters = smoothstep(.25, .6, near.z/max(near.x, .02))*smoothstep(.004, .02, near.z);
    float edge = smoothstep(.02, .1, now.z), changed = 0;
    [unroll] for (int y = -1; y < 2; y++) [unroll] for (int x = -1; x < 2; x++) {
        int2 p = inside(int2(id.xy)+int2(x, y));
        changed = max(changed, abs(Now[p].x-Last[p].x)+abs(Now[p].z-Last[p].z));
    }
    float still = 1-smoothstep(.06, .2, changed), moves = max(smoothstep(.15, .5, near.w), Step);
    held += edge*still*moves*(1-held)*.12;
    held -= edge*(1-still)*held*.3;
    // Nothing bright here any more.
    held *= lerp(.8, 1, saturate(now.x*20+edge));
    if (Noise > 0) held = 0;
    OutColor[id.xy] = float4(held, letters, 0, 0);
}
// How much a light may be lifted here, from 0 to 1.
[numthreads(8,8,1)] void Allow(uint3 id : SV_DispatchThreadID) {
    float still = 0, letters = 0, weight = 0;
    [unroll] for (int y = -2; y < 3; y++) [unroll] for (int x = -2; x < 3; x++) {
        float2 v = Held[inside(int2(id.xy)+int2(x, y))].xy;
        // One sure edge speaks for the letter that it is part of.
        still = max(still, v.x*(1-.12*max(abs(x), abs(y))));
        float w = exp(-(x*x+y*y)/3.);
        letters += v.y*w;
        weight += w;
    }
    // Snow, a sky or a menu is bright all over. It would only blind if it were
    // lifted as much as a lamp or a spark.
    float alone = lerp(1, .2, smoothstep(.12, .7, Near[id.xy].x));
    OutLuma[id.xy] = alone*(1-.93*max(smoothstep(.25, .8, still), .8*letters/weight));
}

Texture2D<float> Lift : register(t1);
// Eight bits become steps once they are pulled apart. Where everything around
// is within two steps, the average of it is what was meant.
float3 even(int2 p, float3 c) {
    static const int2 Ring[12] = {int2(5,2), int2(-2,5), int2(-5,-2), int2(2,-5), int2(9,8), int2(-8,9), int2(-9,-8), int2(8,-9),
                                 int2(19,-3), int2(3,19), int2(-19,3), int2(-3,-19)};
    float3 sum = c, low = c, high = c;
    [unroll] for (int i = 0; i < 12; i++) {
        float3 n = shown(p+Ring[i]);
        sum += n; low = min(low, n); high = max(high, n);
    }
    float3 room = high-low;
    return lerp(sum/13, c, smoothstep(2.6/255, 4./255, most(room)));
}
float3 hlg(uint2 at) {
    // The strip above the picture only holds the driver's label.
    float3 c = Shown[at+uint2(0, uint(First))].rgb, nits;
    static const float3x3 Wide = {.6274, .3293, .0433, .0691, .9195, .0114, .0164, .0880, .8956};
    // White where nobody knows how bright it was. Then it is guessed.
    float known = Count == 2 ? Shown[at+uint2(0, uint(OutSize.y))].r : 1;
    if (Count == 2 && known < .97) {
        // Below the picture lies how bright it was, from light.cpp. The capture
        // left everything darker than 85% of white as it was, and so does this.
        c = c <= .04045 ? c/12.92 : pow((c+.055)/1.055, 2.4);
        float top = most(c);
        float real = exp2(known*5-.25);
        c *= lerp(top, max(real, top), smoothstep(.8, .9, top))/max(top, 1e-4);
        nits = mul(Wide, c)*Total;
    } else if (Count) {
        c = light(even(at, c));
        // White is 203 nits. `Step` is how many times more a lamp gets.
        float up = smoothstep(.5, 1, most(c));
        c *= 203*(1+Step*Lift.SampleLevel(Smooth, (at+.5)/(LevelSize*Level), 0)*up*up);
        nits = mul(Wide, c);
    } else {
        float3 p = pow(c, 1/78.84375);
        nits = 10000*pow(max(p-.8359375, 0)/(18.8515625-18.6875*p), 1/.1593017578125);
    }
    float3 f = saturate(nits/1000);
    float3 e = f*pow(max(dot(f, Weight2020), 1e-6), -.2/1.2);
    return e <= 1./12 ? sqrt(3*e) : .17883277*log(max(12*e-.28466892, 1e-6))+.55991073;
}
[numthreads(8,8,1)] void Raise(uint3 id : SV_DispatchThreadID) {
    TallOut[id.xy] = float4(hlg(id.xy), 1);
}

Texture2D<float4> Tall : register(t0);
RWTexture2D<float> TallY : register(u0);
RWTexture2D<float2> TallC : register(u1);
[numthreads(8,8,1)] void TallPack(uint3 id : SV_DispatchThreadID) {
    TallY[id.xy] = round(64+876*dot(Tall[id.xy].rgb, Weight2020)+dither(id.xy))*64/65535;
}
[numthreads(8,8,1)] void TallColor(uint3 id : SV_DispatchThreadID) {
    int2 p = id.xy*2, end = int2(OutSize)-1;
    float3 c = 0;
    [unroll] for (int y = 0; y < 2; y++) [unroll] for (int x = -1; x < 2; x++)
        c += Tall[clamp(p+int2(x, y), 0, end)].rgb*(x ? .125 : .25);
    float l = dot(c, Weight2020);
    TallC[id.xy] = round(512+896*float2((c.b-l)/1.8814, (c.r-l)/1.4746)+dither(id.xy+7))*64/65535;
}

// Resize with a round window. Enlarging keeps edges inside their neighbours,
// which prevents the usual halos. Shrinking widens the window instead.
float bessel(float x) {
    float y;
    if (x < 8) {
        y = x*x;
        return x*(72362614232.+y*(-7895059235.+y*(242396853.1+y*(-2972611.439+y*(15704.4826-y*30.16036606)))))
            /(144725228442.+y*(2300535178.+y*(18583304.74+y*(99447.43394+y*(376.9991397+y)))));
    }
    float z = 8/x, q = x-2.356194491;
    y = z*z;
    return sqrt(.636619772/x)*(cos(q)*(1+y*(.00183105-y*.00003516396))-z*sin(q)*(.04687499995-y*.0002002690873));
}
float jinc(float d) { float x = 3.14159265*d; return d < 1e-3 ? 1 : 2*bessel(x)/x; }
[numthreads(8,8,1)] void Resize(uint3 id : SV_DispatchThreadID) {
    float2 ratio = Crop.zw/OutSize;
    float wide = max(1, max(ratio.x, ratio.y));
    float2 at = Crop.xy+(id.xy+.5)*ratio-.5;
    int2 base = int2(floor(at));
    int reach = int(ceil(3.2383*wide));
    float4 sum = 0;
    float3 low = 1, high = 0;
    [loop] for (int y = 1-reach; y <= reach; y++) [loop] for (int x = 1-reach; x <= reach; x++) {
        int2 q = base+int2(x, y);
        float d = length(float2(q)-at)/wide;
        if (d >= 3.2383) continue;
        float3 c = Finished[clamp(q, int2(0, 0), int2(SourceSize)-1)].rgb;
        float w = jinc(d)*jinc(d*1.2196699/3.2383);
        sum += float4(c, 1)*w;
        if (d < 1.42) { low = min(low, c); high = max(high, c); }
    }
    float3 c = sum.rgb/sum.a;
    OutColor[id.xy] = float4(wide > 1 ? c : lerp(c, clamp(c, low, high), .8), 1);
}

// Sharpen where there is room, then apply the grade.
Texture3D<float4> Lut : register(t1);
[numthreads(8,8,1)] void Style(uint3 id : SV_DispatchThreadID) {
    int2 p = id.xy, most = int2(OutSize)-1;
    float3 c = Finished[p].rgb;
    if (Sharpen > 0) {
        float3 n = Finished[clamp(p+int2(0,-1), 0, most)].rgb, s = Finished[clamp(p+int2(0,1), 0, most)].rgb;
        float3 w = Finished[clamp(p+int2(-1,0), 0, most)].rgb, e = Finished[clamp(p+int2(1,0), 0, most)].rgb;
        float l = luma(c);
        float low = min(l, min(min(luma(n), luma(s)), min(luma(w), luma(e))));
        float high = max(l, max(max(luma(n), luma(s)), max(luma(w), luma(e))));
        float room = sqrt(saturate(min(low, 1-high)/max(high, .02)));
        float k = room*Sharpen*.2;
        c = saturate((c-(n+s+w+e)*k)/(1-4*k));
    }
    if (HasLut) {
        uint n, a, b; Lut.GetDimensions(n, a, b);
        c = Lut.SampleLevel(Smooth, (saturate(c)*(n-1)+.5)/n, 0).rgb;
    }
    OutColor[id.xy] = float4(c, 1);
}
)HLSL";
