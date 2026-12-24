#pragma once
#include <filesystem>
#include <fstream>
#include <vector>
#include <d3dcompiler.h>

// Draw once per selected owned input. Repeated deadlines reuse its pixels.
// The shared preview and both NV12 conversion paths see the same image.
class ClipImage {
    winrt::com_ptr<ID3D11VertexShader> vertex;
    winrt::com_ptr<ID3D11PixelShader> pixel;
    winrt::com_ptr<ID3D11ShaderResourceView> view;
    winrt::com_ptr<ID3D11SamplerState> sampler;
    winrt::com_ptr<ID3D11BlendState> blend;
    std::array<winrt::com_ptr<ID3D11RenderTargetView>,3> targets;
    std::array<bool,3> fresh{};
    D3D11_VIEWPORT viewport{};
public:
    ClipImage(ID3D11Device* gpu,const Framing& frame,const std::filesystem::path& path) {
        using winrt::check_hresult;
        std::ifstream file(path,std::ios::binary);
        UINT header[5]{};
        file.read(reinterpret_cast<char*>(header),sizeof(header));
        const auto w=header[0],h=header[1],size=header[2],x=header[3],y=header[4];
        if (!file || !w || !h || w>1024 || h>1024 || size<5 || size>75 || x>100 || y>100)
            throw std::runtime_error("Invalid clip image");
        std::vector<BYTE> bytes(w*h*4);
        if (!file.read(reinterpret_cast<char*>(bytes.data()),bytes.size()) || file.peek()!=EOF)
            throw std::runtime_error("Incomplete clip image");
        const auto s=frame.source,t=frame.target;
        const float tw=float(t.right-t.left),th=float(t.bottom-t.top);
        const float sw=float(s.right-s.left),sh=float(s.bottom-s.top);
        const float fit=std::min(tw/w,th/h)*size/100.f;
        viewport.Width=sw*(fit*w/tw);
        viewport.Height=sh*(fit*h/th);
        viewport.TopLeftX=s.left+(sw-viewport.Width)*x/100.f;
        viewport.TopLeftY=s.top+(sh-viewport.Height)*y/100.f;
        viewport.MaxDepth=1.f;
        D3D11_TEXTURE2D_DESC d{};
        d.Width=w; d.Height=h; d.MipLevels=d.ArraySize=d.SampleDesc.Count=1;
        d.Format=DXGI_FORMAT_R8G8B8A8_UNORM;
        d.Usage=D3D11_USAGE_IMMUTABLE;
        d.BindFlags=D3D11_BIND_SHADER_RESOURCE;
        D3D11_SUBRESOURCE_DATA data{bytes.data(),w*4,0};
        winrt::com_ptr<ID3D11Texture2D> texture;
        check_hresult(gpu->CreateTexture2D(&d,&data,texture.put()));
        check_hresult(gpu->CreateShaderResourceView(texture.get(),nullptr,view.put()));
        static const char program[]=R"(
struct V { float4 pos : SV_POSITION; float2 uv : TEXCOORD0; };
V vs(uint n : SV_VertexID) {
    V v;
    v.uv=float2((n<<1)&2,n&2);
    v.pos=float4(v.uv*float2(2,-2)+float2(-1,1),0,1);
    return v;
}
Texture2D<float4> logo : register(t0);
SamplerState linearClamp : register(s0);
float4 ps(V v) : SV_Target { return logo.Sample(linearClamp,v.uv); }
)";
        static winrt::com_ptr<ID3DBlob> vs,ps;
        if (!vs) check_hresult(D3DCompile(program,sizeof(program)-1,nullptr,nullptr,nullptr,"vs","vs_5_0",0,0,vs.put(),nullptr));
        if (!ps) check_hresult(D3DCompile(program,sizeof(program)-1,nullptr,nullptr,nullptr,"ps","ps_5_0",0,0,ps.put(),nullptr));
        check_hresult(gpu->CreateVertexShader(vs->GetBufferPointer(),vs->GetBufferSize(),nullptr,vertex.put()));
        check_hresult(gpu->CreatePixelShader(ps->GetBufferPointer(),ps->GetBufferSize(),nullptr,pixel.put()));
        D3D11_SAMPLER_DESC sample{};
        sample.Filter=D3D11_FILTER_MIN_MAG_LINEAR_MIP_POINT;
        sample.AddressU=sample.AddressV=sample.AddressW=D3D11_TEXTURE_ADDRESS_CLAMP;
        sample.ComparisonFunc=D3D11_COMPARISON_NEVER;
        sample.MaxAnisotropy=1;
        check_hresult(gpu->CreateSamplerState(&sample,sampler.put()));
        D3D11_BLEND_DESC b{};
        auto& rt=b.RenderTarget[0];
        rt.BlendEnable=TRUE;
        rt.SrcBlend=rt.SrcBlendAlpha=D3D11_BLEND_ONE;
        rt.DestBlend=rt.DestBlendAlpha=D3D11_BLEND_INV_SRC_ALPHA;
        rt.BlendOp=rt.BlendOpAlpha=D3D11_BLEND_OP_ADD;
        rt.RenderTargetWriteMask=D3D11_COLOR_WRITE_ENABLE_ALL;
        check_hresult(gpu->CreateBlendState(&b,blend.put()));
    }
    void bind(ID3D11Device* gpu,unsigned i,ID3D11Texture2D* texture) {
        winrt::check_hresult(gpu->CreateRenderTargetView(texture,nullptr,targets.at(i).put()));
    }
    bool pristine(unsigned i) const { return fresh.at(i); }
    void copied(unsigned i) { fresh.at(i)=true; }
    void draw(ID3D11DeviceContext* ctx,unsigned i) {
        if (!fresh.at(i)) return;
        fresh[i]=false;
        auto target=targets[i].get();
        auto picture=view.get();
        auto filter=sampler.get();
        ctx->OMSetRenderTargets(1,&target,nullptr);
        ctx->OMSetBlendState(blend.get(),nullptr,~0u);
        ctx->RSSetViewports(1,&viewport);
        ctx->IASetInputLayout(nullptr);
        ctx->IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
        ctx->VSSetShader(vertex.get(),nullptr,0);
        ctx->PSSetShader(pixel.get(),nullptr,0);
        ctx->PSSetShaderResources(0,1,&picture);
        ctx->PSSetSamplers(0,1,&filter);
        ctx->Draw(3,0);
        ctx->OMSetRenderTargets(0,nullptr,nullptr);
    }
};
