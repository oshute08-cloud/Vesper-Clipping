#pragma once
#include <d3dcompiler.h>
#include "framing.h"
#include <map>
#include <string>
#include <tuple>

// P15/P16. This variant has exactly one writer for each luma sample and
// UV pair. Each SRV contains only the visible, even-width crop.
class FusedScale {
    winrt::com_ptr<ID3D11ComputeShader> shader;
    winrt::com_ptr<ID3D11SamplerState> sampler;
    std::array<winrt::com_ptr<ID3D11ShaderResourceView>,3> source;
    std::array<winrt::com_ptr<ID3D11UnorderedAccessView>,8> y, uv;
    winrt::com_ptr<ID3D11Buffer> mapping;
    unsigned groupWidth;
    Canvas canvas;
public:
    FusedScale(ID3D11Device* device, unsigned width, const Framing& frame,
               unsigned inputWidth,unsigned inputHeight,Canvas size) : groupWidth(width), canvas(size) {
        // An odd source has one padded column, so it always needs the mapping.
        const bool framed=!frame.identity || unsigned(frame.source.right-frame.source.left)!=inputWidth;
        if (framed) {
            const RECT& s=frame.source;
            const RECT& t=frame.target;
            const float values[]={
                float(s.left)/inputWidth,float(s.top)/inputHeight,
                float(s.right-s.left)/inputWidth,float(s.bottom-s.top)/inputHeight,
                float(t.left),float(t.top),1.f/(t.right-t.left),1.f/(t.bottom-t.top)};
            D3D11_BUFFER_DESC buffer{};
            buffer.ByteWidth=sizeof(values);
            buffer.BindFlags=D3D11_BIND_CONSTANT_BUFFER;
            buffer.Usage=D3D11_USAGE_IMMUTABLE;
            D3D11_SUBRESOURCE_DATA data{values,0,0};
            winrt::check_hresult(device->CreateBuffer(&buffer,&data,mapping.put()));
        }
        static const char program[] = R"(
#ifdef FRAMED
cbuffer Framing : register(b0) { float4 crop; float4 dest; };
#endif
Texture2D<float4> src : register(t0);
SamplerState linearClamp : register(s0);
RWTexture2D<float> yPlane : register(u0);
RWTexture2D<float2> uvPlane : register(u1);
float luma(float3 rgb) {return dot(rgb,float3(0.2126,0.7152,0.0722));}
[numthreads(GROUP_WIDTH,8,1)]
void main(uint3 thread : SV_DispatchThreadID) {
    uint2 cell = thread.xy;
    if (cell.x >= WIDTH/2 || cell.y >= HEIGHT/2) return;
    float3 average = 0;
    [unroll] for (uint i=0; i<4; i++) {
        uint2 pixel = cell*2 + uint2(i%2,i/2);
#ifdef FRAMED
        float2 local = (float2(pixel)+0.5-dest.xy)*dest.zw;
        float3 rgb = 0;
        if (all(local>=0) && all(local<1))
            rgb = src.SampleLevel(linearClamp,crop.xy+local*crop.zw,0).rgb;
#else
        float2 coords = (float2(pixel)+0.5)/float2(WIDTH,HEIGHT);
        float3 rgb = src.SampleLevel(linearClamp,coords,0).rgb;
#endif
        yPlane[pixel] = (16.0+219.0*luma(rgb))/255.0;
        average += rgb*0.25;
    }
    float2 chroma = (average.br-luma(average))/float2(1.0-0.0722,1.0-0.2126);
    uvPlane[cell] = (128.0 + 112.0*chroma)/255.0;
}
)";
        const auto across=std::to_string(canvas.w), down=std::to_string(canvas.h);
        const D3D_SHADER_MACRO defines[] = {{"GROUP_WIDTH",width==8?"8":"16"},
            {"WIDTH",across.c_str()},{"HEIGHT",down.c_str()},
            {framed?"FRAMED":nullptr,"1"},{nullptr,nullptr}};
        // Switching sources rebuilds this object. Compile each variant once.
        static std::map<std::tuple<unsigned,bool,int,int>,winrt::com_ptr<ID3DBlob>> compiled;
        auto& code = compiled[{width,framed,canvas.w,canvas.h}];
        winrt::com_ptr<ID3DBlob> errors;
        auto hr = code ? S_OK : D3DCompile(program,sizeof(program)-1,"vesper",defines,nullptr,"main","cs_5_0",
                             D3DCOMPILE_OPTIMIZATION_LEVEL3,0,code.put(),errors.put());
        if (FAILED(hr) && errors)
            throw std::runtime_error(static_cast<const char*>(errors->GetBufferPointer()));
        winrt::check_hresult(hr);
        winrt::check_hresult(device->CreateComputeShader(code->GetBufferPointer(),code->GetBufferSize(),
                                                         nullptr,shader.put()));
        D3D11_SAMPLER_DESC desc{};
        desc.Filter = D3D11_FILTER_MIN_MAG_LINEAR_MIP_POINT;
        desc.AddressU = desc.AddressV = desc.AddressW = D3D11_TEXTURE_ADDRESS_CLAMP;
        desc.ComparisonFunc = D3D11_COMPARISON_NEVER;
        desc.MaxAnisotropy = 1;
        winrt::check_hresult(device->CreateSamplerState(&desc,sampler.put()));
    }
    void input(ID3D11Device* device, unsigned i, ID3D11Texture2D* t) {
        winrt::check_hresult(device->CreateShaderResourceView(t,nullptr,source.at(i).put()));
    }
    void output(ID3D11Device* device, unsigned i, ID3D11Texture2D* t) {
        D3D11_UNORDERED_ACCESS_VIEW_DESC view{};
        view.ViewDimension = D3D11_UAV_DIMENSION_TEXTURE2D;
        view.Format = DXGI_FORMAT_R8_UNORM;
        winrt::check_hresult(device->CreateUnorderedAccessView(t,&view,y.at(i).put()));
        view.Format = DXGI_FORMAT_R8G8_UNORM;
        winrt::check_hresult(device->CreateUnorderedAccessView(t,&view,uv.at(i).put()));
    }
    void run(ID3D11DeviceContext* context, unsigned i, unsigned slot) {
        auto inputView = source.at(i).get();
        auto sampling = sampler.get();
        ID3D11UnorderedAccessView* planes[]{y.at(slot).get(),uv.at(slot).get()};
        if (mapping) {
            auto params=mapping.get();
            context->CSSetConstantBuffers(0,1,&params);
        }
        context->CSSetShader(shader.get(),nullptr,0);
        context->CSSetShaderResources(0,1,&inputView);
        context->CSSetSamplers(0,1,&sampling);
        context->CSSetUnorderedAccessViews(0,2,planes,nullptr);
        context->Dispatch((canvas.w/2+groupWidth-1)/groupWidth,(canvas.h/2+7)/8,1);
        inputView = nullptr;
        planes[0] = planes[1] = nullptr;
        context->CSSetShaderResources(0,1,&inputView);
        context->CSSetUnorderedAccessViews(0,2,planes,nullptr);
    }
};

// Sparse D3D timestamps bracket transform commands. Read only after the final
// batch event. These are GPU timeline spans, not per-engine utilization.
class GpuTimes {
    using Query = winrt::com_ptr<ID3D11Query>;
    struct Pair { Query start, end; };
    Query clock;
    std::vector<Pair> samples;
    unsigned used = 0;
    template<class T>
    static T read(ID3D11DeviceContext* ctx, const Query& query) {
        T value{};
        if (ctx->GetData(query.get(),&value,sizeof(value),0)!=S_OK)
            throw std::runtime_error("GPU timestamp unavailable");
        return value;
    }
public:
    GpuTimes(ID3D11Device* device, unsigned seconds) : samples((seconds*120+15)/16) {
        D3D11_QUERY_DESC desc{D3D11_QUERY_TIMESTAMP_DISJOINT,0};
        winrt::check_hresult(device->CreateQuery(&desc,clock.put()));
        desc.Query = D3D11_QUERY_TIMESTAMP;
        for (auto& pair : samples) {
            winrt::check_hresult(device->CreateQuery(&desc,pair.start.put()));
            winrt::check_hresult(device->CreateQuery(&desc,pair.end.put()));
        }
    }
    void start(ID3D11DeviceContext* ctx) {
        if (!used) ctx->Begin(clock.get());
        ctx->End(samples.at(used).start.get());
    }
    void end(ID3D11DeviceContext* ctx) { ctx->End(samples.at(used++).end.get()); }
    void finish(ID3D11DeviceContext* ctx) { if (used) ctx->End(clock.get()); }
    void report(ID3D11DeviceContext* ctx) const {
        if (!used) return;
        auto rate = read<D3D11_QUERY_DATA_TIMESTAMP_DISJOINT>(ctx,clock);
        if (rate.Disjoint || !rate.Frequency) {
            printf("\"gpu_disjoint\":true,");
            return;
        }
        printf("\"gpu_us\":[");
        for (unsigned i=0;i<used;++i) {
            auto a = read<UINT64>(ctx,samples[i].start);
            auto b = read<UINT64>(ctx,samples[i].end);
            if (b < a) throw std::runtime_error("GPU timestamp regression");
            printf("%s%.3f",i?",":"",(b-a)*1000000.0/rate.Frequency);
        }
        printf("],");
    }
};
