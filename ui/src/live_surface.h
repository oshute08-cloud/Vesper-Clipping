#pragma once
#include "../../lab/framing.h"
#include <d3dcompiler.h>

// UI device only. The shared source is sampled, never a render target.
struct LiveSurface {
    struct Params { float crop[4], target[4], camera[4]; } params{};
    ComPtr<ID3D11VertexShader> vertex;
    ComPtr<ID3D11PixelShader> pixel;
    ComPtr<ID3D11ShaderResourceView> game, webcam;
    ComPtr<ID3D11Texture2D> video;
    ComPtr<ID3D11Buffer> constants;
    ComPtr<ID3D11SamplerState> sampler;
    ComPtr<ID3D11RenderTargetView> output;
    UINT width{},height{},cw{},ch{};
    UINT64 sequence{};
    bool init(ID3D11Device* device,IDXGISwapChain1* chain,ID3D11Texture2D* image) {
        D3D11_TEXTURE2D_DESC d{};
        image->GetDesc(&d);
        width=d.Width;
        height=d.Height;
        ComPtr<ID3D11Texture2D> buffer;
        if (FAILED(chain->GetBuffer(0,IID_PPV_ARGS(&buffer))) ||
            FAILED(device->CreateRenderTargetView(buffer.Get(),nullptr,&output)) ||
            FAILED(device->CreateShaderResourceView(image,nullptr,&game))) return false;
        static constexpr char code[]=R"(
cbuffer Scene : register(b0) { float4 crop; float4 target; float4 camera; };
Texture2D<float4> game : register(t0);
Texture2D<float4> webcam : register(t1);
SamplerState linearClamp : register(s0);
float4 vs(uint id : SV_VertexID) : SV_POSITION {
    return float4(float2((id<<1)&2,id&2)*float2(2,-2)+float2(-1,1),0,1);
}
float4 ps(float4 p : SV_POSITION) : SV_Target {
    float2 uv=p.xy/float2(1920,1080);
    if (camera.w>0) {
        float2 local=(uv-camera.xy)*camera.zw;
        if (all(local>=0) && all(local<1))
            return float4(webcam.SampleLevel(linearClamp,local,0).rgb,1);
    }
    float2 coords=(p.xy-target.xy)*target.zw;
    if (any(coords<0) || any(coords>=1)) return float4(0,0,0,1);
    return float4(game.SampleLevel(linearClamp,crop.xy+coords*crop.zw,0).rgb,1);
}
)";
        ComPtr<ID3DBlob> vs,ps;
        if (FAILED(D3DCompile(code,sizeof(code)-1,nullptr,nullptr,nullptr,"vs","vs_5_0",0,0,&vs,nullptr)) ||
            FAILED(D3DCompile(code,sizeof(code)-1,nullptr,nullptr,nullptr,"ps","ps_5_0",0,0,&ps,nullptr)) ||
            FAILED(device->CreateVertexShader(vs->GetBufferPointer(),vs->GetBufferSize(),nullptr,&vertex)) ||
            FAILED(device->CreatePixelShader(ps->GetBufferPointer(),ps->GetBufferSize(),nullptr,&pixel))) return false;
        D3D11_BUFFER_DESC b{};
        b.ByteWidth=sizeof(Params);
        b.BindFlags=D3D11_BIND_CONSTANT_BUFFER;
        D3D11_SAMPLER_DESC s{};
        s.Filter=D3D11_FILTER_MIN_MAG_LINEAR_MIP_POINT;
        s.AddressU=s.AddressV=s.AddressW=D3D11_TEXTURE_ADDRESS_CLAMP;
        s.MaxAnisotropy=1;
        s.ComparisonFunc=D3D11_COMPARISON_NEVER;
        return SUCCEEDED(device->CreateBuffer(&b,nullptr,&constants)) &&
               SUCCEEDED(device->CreateSamplerState(&s,&sampler));
    }
    bool update(ID3D11Device* device,ID3D11DeviceContext* ctx,int mode,const float* rect,
                const BYTE* data,UINT w,UINT h,UINT64 generation,bool mirror) {
        const Framing layout(width,height,mode);
        const auto s=layout.source,t=layout.target;
        params={{float(s.left)/width,float(s.top)/height,float(s.right-s.left)/width,float(s.bottom-s.top)/height},
                {float(t.left),float(t.top),1.f/(t.right-t.left),1.f/(t.bottom-t.top)},{}};
        if (!data) {
            webcam.Reset(); video.Reset(); cw=ch=0; sequence=0;
            return true;
        }
        if (!w || !h || w>1280 || h>720 || rect[2]<=0 || rect[3]<=0) return false;
        if (cw!=w || ch!=h) {
            webcam.Reset(); video.Reset();
            D3D11_TEXTURE2D_DESC d{};
            d.Width=w; d.Height=h; d.MipLevels=d.ArraySize=d.SampleDesc.Count=1;
            d.Format=DXGI_FORMAT_R8G8B8A8_UNORM;
            d.BindFlags=D3D11_BIND_SHADER_RESOURCE;
            if (FAILED(device->CreateTexture2D(&d,nullptr,&video)) ||
                FAILED(device->CreateShaderResourceView(video.Get(),nullptr,&webcam))) return false;
            cw=w; ch=h; sequence=0;
        }
        if (sequence!=generation) {
            ctx->UpdateSubresource(video.Get(),0,nullptr,data,4*w,0);
            sequence=generation;
        }
        params.camera[0]=rect[0]+(mirror?rect[2]:0);
        params.camera[1]=rect[1];
        params.camera[2]=(mirror?-1.f:1.f)/rect[2];
        params.camera[3]=1.f/rect[3];
        return true;
    }
    void draw(ID3D11DeviceContext* ctx) {
        D3D11_VIEWPORT viewport{0,0,1920,1080,0,1};
        ctx->RSSetViewports(1,&viewport);
        ctx->OMSetRenderTargets(1,output.GetAddressOf(),nullptr);
        ctx->IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
        ctx->VSSetShader(vertex.Get(),nullptr,0);
        ctx->PSSetShader(pixel.Get(),nullptr,0);
        ctx->UpdateSubresource(constants.Get(),0,nullptr,&params,0,0);
        ctx->PSSetConstantBuffers(0,1,constants.GetAddressOf());
        ctx->PSSetSamplers(0,1,sampler.GetAddressOf());
        ID3D11ShaderResourceView* views[]{game.Get(),webcam.Get()};
        ctx->PSSetShaderResources(0,2,views);
        ctx->Draw(3,0);
        views[0]=views[1]=nullptr;
        ctx->PSSetShaderResources(0,2,views);
        ctx->OMSetRenderTargets(0,nullptr,nullptr);
    }
};
