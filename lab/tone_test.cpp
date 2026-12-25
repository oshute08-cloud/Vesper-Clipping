// Checks the HDR to SDR conversion with made up frames. No screen is needed.
#define NOMINMAX
#include <windows.h>
#include <unknwn.h>
#include <winrt/base.h>
#include "tone.h"
#include <cstdio>
#include <cstdint>

using winrt::check_hresult;
static float linear(float v) { return v<=0.04045f ? v/12.92f : std::pow((v+0.055f)/1.055f,2.4f); }
static float encoded(float v) { return v<=0.0031308f ? v*12.92f : 1.055f*std::pow(v,1/2.4f)-0.055f; }

struct Picture { UINT w, h; std::vector<uint8_t> bgra; };
static Picture run(ID3D11Device* device, ID3D11DeviceContext* context, HdrScreen screen, UINT w, UINT h, const std::vector<float>& rgba, float top=0) {
    const UINT wide=w+(w&1);
    ToneMap tone(device,screen,w,h);
    tone.hold(top ? top : screen.peak/screen.white);
    D3D11_TEXTURE2D_DESC d{w,h,1,1,DXGI_FORMAT_R32G32B32A32_FLOAT,{1,0},D3D11_USAGE_IMMUTABLE,D3D11_BIND_SHADER_RESOURCE,0,0};
    D3D11_SUBRESOURCE_DATA data{rgba.data(),w*16,0};
    winrt::com_ptr<ID3D11Texture2D> source, target, staging;
    check_hresult(device->CreateTexture2D(&d,&data,source.put()));
    d={wide,h,1,1,DXGI_FORMAT_B8G8R8A8_UNORM,{1,0},D3D11_USAGE_DEFAULT,D3D11_BIND_RENDER_TARGET,0,0};
    check_hresult(device->CreateTexture2D(&d,nullptr,target.put()));
    d.Usage=D3D11_USAGE_STAGING; d.BindFlags=0; d.CPUAccessFlags=D3D11_CPU_ACCESS_READ;
    check_hresult(device->CreateTexture2D(&d,nullptr,staging.put()));
    tone.bind(device,0,target.get());
    tone.draw(context,source.get(),0,wide,h);
    context->CopyResource(staging.get(),target.get());
    D3D11_MAPPED_SUBRESOURCE map{};
    check_hresult(context->Map(staging.get(),0,D3D11_MAP_READ,0,&map));
    Picture out{wide,h,{}};
    for (UINT y=0;y<h;++y) out.bgra.insert(out.bgra.end(),(uint8_t*)map.pData+y*map.RowPitch,(uint8_t*)map.pData+y*map.RowPitch+wide*4);
    context->Unmap(staging.get(),0);
    return out;
}
static int failures=0;
static void expect(bool good, const char* what) { printf("%s %s\n",good ? "ok  " : "FAIL",what); failures+=!good; }

int main() {
    winrt::com_ptr<ID3D11Device> device;
    winrt::com_ptr<ID3D11DeviceContext> context;
    check_hresult(D3D11CreateDevice(nullptr,D3D_DRIVER_TYPE_HARDWARE,nullptr,0,nullptr,0,D3D11_SDK_VERSION,device.put(),nullptr,context.put()));
    // Every shade of an ordinary picture comes back as it was, also with an odd width.
    std::vector<float> v;
    for (int i=0;i<255;++i) for (float c:{linear(i/255.f),linear((254-i)/255.f),linear(((i*7)%256)/255.f),1.f}) v.push_back(c);
    auto p=run(device.get(),context.get(),{1,1},255,1,v);
    int worst=0;
    for (int i=0;i<255;++i) for (auto [k,want]:{std::pair{2,i},{1,254-i},{0,(i*7)%256}}) worst=std::max(worst,std::abs(p.bgra[i*4+k]-want));
    expect(worst<=1 && p.w==256,"an SDR picture is unchanged");
    expect(!memcmp(&p.bgra[254*4],&p.bgra[255*4],4),"the spare column repeats the last one");
    // The desktop on an HDR screen: white lies at 240 nits.
    const HdrScreen screen{3,1000/80.f};
    v.clear();
    const float grey[]={0,.05f,.2f,.5f,.8f,1,1.5f,2,3,4.1f,9};
    for (float g:grey) for (int k=0;k<4;++k) v.push_back(k==3 ? 1 : g*screen.white);
    p=run(device.get(),context.get(),screen,11,1,v);
    bool same=true, rising=true;
    for (int i=0;i<11;++i) {
        const int got=p.bgra[i*4+1];
        printf("     %.2f times white -> %d\n",grey[i],got);
        if (grey[i]<=.8f) same&=std::abs(got-int(std::lround(encoded(grey[i])*255)))<=1;
        if (i) rising&=got>=p.bgra[(i-1)*4+1];
    }
    expect(same,"below the knee nothing changes");
    expect(rising && p.bgra[5*4+1]>=243 && p.bgra[8*4+1]<255,"white stays white and highlights keep some shape");
    // Bright orange stays orange. Colours outside of SDR do not wrap around.
    v={9,4.5f,.9f,1, -.3f,1.5f,.1f,1, 0,0,30,1};
    p=run(device.get(),context.get(),screen,3,1,v);
    const float r=linear(p.bgra[2]/255.f), g=linear(p.bgra[1]/255.f), b=linear(p.bgra[0]/255.f);
    expect(std::abs(g/r-.5f)<.02f && std::abs(b/r-.1f)<.02f && r>.9f,"a bright colour keeps its hue");
    expect(p.bgra[4+2]==0 && p.bgra[8+0]==255 && p.bgra[8+1]==0,"extreme colours are clipped, not wrapped");
    // It finds out by itself how bright the picture is.
    {
        constexpr UINT W=320, H=180;
        ToneMap tone(device.get(),screen,W,H);
        D3D11_TEXTURE2D_DESC d{W,H,1,1,DXGI_FORMAT_R32G32B32A32_FLOAT,{1,0},D3D11_USAGE_DEFAULT,D3D11_BIND_SHADER_RESOURCE,0,0};
        winrt::com_ptr<ID3D11Texture2D> source, target;
        check_hresult(device->CreateTexture2D(&d,nullptr,source.put()));
        d.Format=DXGI_FORMAT_B8G8R8A8_UNORM; d.BindFlags=D3D11_BIND_RENDER_TARGET;
        check_hresult(device->CreateTexture2D(&d,nullptr,target.put()));
        tone.bind(device.get(),0,target.get());
        const auto play=[&](float light, UINT width, int frames) {
            std::vector<float> all(W*H*4,.5f);
            for (UINT y=0;y<H;++y) for (UINT x=0;x<width;++x) for (int k=0;k<3;++k) all[(y*W+x)*4+k]=light*screen.white;
            context->UpdateSubresource(source.get(),0,nullptr,all.data(),W*16,0);
            for (int i=0;i<frames;++i) { tone.draw(context.get(),source.get(),0,W,H); context->Flush(); Sleep(1); }
            return tone.brightest();
        };
        const float plain=play(1,W,120), flash=play(3,W/2,240), held=play(1,W,30), over=play(1,W,1200), spot=play(3,2,120);
        printf("     plain %.2f, highlight %.2f, just after %.2f, later %.2f, tiny spot %.2f\n",plain,flash,held,over,spot);
        expect(plain==1 && over==1 && spot==1,"without highlights white keeps all of its room");
        expect(std::abs(flash-3)<.02f && held>2,"highlights are found, and let go of slowly");
    }
    const auto real=hdrScreen(MonitorFromPoint({0,0},MONITOR_DEFAULTTOPRIMARY));
    printf("This screen: %s\n",real ? "HDR" : "SDR");
    return failures;
}
