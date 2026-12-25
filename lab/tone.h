#pragma once
#include <d3d11.h>
#include <d3dcompiler.h>
#include <dxgi1_6.h>
#include <algorithm>
#include <array>
#include <cmath>
#include <optional>
#include <vector>

// How a screen shows HDR. One unit is 80 nits, as in the captured frames.
struct HdrScreen {
    float white=1;  // Where the desktop's own white lies.
    float peak=1;   // The brightest that the screen can show.
};
// The HDR mode of a monitor, or nothing while it is in SDR.
inline std::optional<HdrScreen> hdrScreen(HMONITOR monitor) {
    wchar_t set[8]{};
    const auto length=GetEnvironmentVariableW(L"VESPER_HDR",set,8);
    if (length==1 && set[0]==L'0') return std::nullopt;
    // Take the same path on an SDR screen, where it must change nothing.
    if (length==4 && !wcscmp(set,L"test")) return HdrScreen{};
    winrt::com_ptr<IDXGIFactory1> factory;
    if (!monitor || FAILED(CreateDXGIFactory1(IID_PPV_ARGS(factory.put())))) return std::nullopt;
    winrt::com_ptr<IDXGIAdapter1> adapter;
    for (UINT a=0; factory->EnumAdapters1(a,adapter.put())==S_OK; ++a, adapter=nullptr) {
        winrt::com_ptr<IDXGIOutput> output;
        for (UINT o=0; adapter->EnumOutputs(o,output.put())==S_OK; ++o, output=nullptr) {
            const auto newer=output.try_as<IDXGIOutput6>();
            DXGI_OUTPUT_DESC1 desc{};
            if (!newer || FAILED(newer->GetDesc1(&desc)) || desc.Monitor!=monitor) continue;
            if (desc.ColorSpace!=DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020) return std::nullopt;
            HdrScreen screen{2.5f,std::max(desc.MaxLuminance,400.f)/80};
            UINT32 paths{}, modes{};
            if (GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS,&paths,&modes)==ERROR_SUCCESS) {
                std::vector<DISPLAYCONFIG_PATH_INFO> path(paths);
                std::vector<DISPLAYCONFIG_MODE_INFO> mode(modes);
                if (QueryDisplayConfig(QDC_ONLY_ACTIVE_PATHS,&paths,path.data(),&modes,mode.data(),nullptr)!=ERROR_SUCCESS)
                    paths=0;
                for (UINT32 i=0;i<paths;++i) {
                    DISPLAYCONFIG_SOURCE_DEVICE_NAME name{};
                    name.header={DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,sizeof(name),path[i].sourceInfo.adapterId,
                                 path[i].sourceInfo.id};
                    if (DisplayConfigGetDeviceInfo(&name.header) || wcscmp(name.viewGdiDeviceName,desc.DeviceName)) continue;
                    DISPLAYCONFIG_SDR_WHITE_LEVEL level{};
                    level.header={DISPLAYCONFIG_DEVICE_INFO_GET_SDR_WHITE_LEVEL,sizeof(level),path[i].targetInfo.adapterId,
                                  path[i].targetInfo.id};
                    if (!DisplayConfigGetDeviceInfo(&level.header) && level.SDRWhiteLevel)
                        screen.white=level.SDRWhiteLevel/1000.f;
                }
            }
            return screen;
        }
    }
    return std::nullopt;
}

// Turns linear HDR frames into the ordinary picture that everything after it
// expects. While nothing is brighter than white, it changes nothing. When there
// is, light above 85% of white is pressed into what is left, by its strongest
// colour, so it keeps its hue. A few times a second it looks how bright the
// picture gets, and it follows that gently.
class ToneMap {
    static constexpr UINT LOOK=24;  // Frames between two looks.
    const HdrScreen screen;
    const UINT columns, rows;
    winrt::com_ptr<ID3D11ComputeShader> meter;
    winrt::com_ptr<ID3D11Buffer> found, answer;
    winrt::com_ptr<ID3D11UnorderedAccessView> write;
    float top=1, goal=1;
    unsigned drawn=0;
    bool asked=false, fixed=false;
    winrt::com_ptr<ID3D11VertexShader> corner;
    winrt::com_ptr<ID3D11PixelShader> shader;
    winrt::com_ptr<ID3D11RasterizerState> both;
    winrt::com_ptr<ID3D11Buffer> values;
    std::array<winrt::com_ptr<ID3D11RenderTargetView>,3> targets;
    static winrt::com_ptr<ID3DBlob> compile(const char* entry, const char* model) {
        static const char program[]=R"(
Texture2D<float4> frame : register(t0);
cbuffer Screen : register(b0) { float white; float top; uint2 last; };
RWStructuredBuffer<uint> found : register(u0);
[numthreads(8,8,1)]
void measure(uint3 id : SV_DispatchThreadID) {
    uint2 at = id.xy*8+4;
    if (any(at > last)) return;
    float3 c = frame.Load(int3(at,0)).rgb/white;
    float most = max(c.r,max(c.g,c.b));
    // A few stray points do not count.
    if (most > 1.02) { InterlockedMax(found[0],uint(min(most,1000)*1000)); InterlockedAdd(found[1],1); }
}
float4 corner(uint i : SV_VertexID) : SV_Position {
    return float4(i==1 ? 3 : -1, i==2 ? -3 : 1, 0, 1);
}
float4 press(float4 at : SV_Position) : SV_Target {
    float3 c = max(frame.Load(int3(min(uint2(at.xy),last),0)).rgb,0)/white;
    const float knee = 0.85;
    float most = max(c.r,max(c.g,c.b));
    if (most > knee) {
        float x = (min(most,top)-knee)/(1-knee), end = (top-knee)/(1-knee);
        c *= (knee+(1-knee)*x*(1+x/(end*end))/(1+x))/most;
    }
    c = min(c,1);
    return float4(c <= 0.0031308 ? c*12.92 : 1.055*pow(max(c,1e-6),1/2.4)-0.055, 1);
}
)";
        winrt::com_ptr<ID3DBlob> code, message;
        winrt::check_hresult(D3DCompile(program,sizeof(program)-1,"tone",nullptr,nullptr,entry,model,
                                        D3DCOMPILE_OPTIMIZATION_LEVEL3,0,code.put(),message.put()));
        return code;
    }
public:
    ToneMap(ID3D11Device* device, HdrScreen shown, UINT width, UINT height)
        : screen(shown), columns(width), rows(height) {
        static const auto vertex=compile("corner","vs_5_0"), pixel=compile("press","ps_5_0"), look=compile("measure","cs_5_0");
        winrt::check_hresult(device->CreateComputeShader(look->GetBufferPointer(),look->GetBufferSize(),nullptr,meter.put()));
        winrt::check_hresult(device->CreateVertexShader(vertex->GetBufferPointer(),vertex->GetBufferSize(),nullptr,corner.put()));
        winrt::check_hresult(device->CreatePixelShader(pixel->GetBufferPointer(),pixel->GetBufferSize(),nullptr,shader.put()));
        D3D11_RASTERIZER_DESC raster{D3D11_FILL_SOLID,D3D11_CULL_NONE};
        raster.DepthClipEnable=TRUE;
        winrt::check_hresult(device->CreateRasterizerState(&raster,both.put()));
        D3D11_BUFFER_DESC buffer{16,D3D11_USAGE_DEFAULT,D3D11_BIND_CONSTANT_BUFFER};
        winrt::check_hresult(device->CreateBuffer(&buffer,nullptr,values.put()));
        buffer={8,D3D11_USAGE_DEFAULT,D3D11_BIND_UNORDERED_ACCESS,0,D3D11_RESOURCE_MISC_BUFFER_STRUCTURED,4};
        winrt::check_hresult(device->CreateBuffer(&buffer,nullptr,found.put()));
        winrt::check_hresult(device->CreateUnorderedAccessView(found.get(),nullptr,write.put()));
        buffer={8,D3D11_USAGE_STAGING,0,D3D11_CPU_ACCESS_READ,0,0};
        winrt::check_hresult(device->CreateBuffer(&buffer,nullptr,answer.put()));
    }
    // For tests: a picture that gets this many times brighter than white.
    void hold(float times) { top=std::max(times,1.f); fixed=true; }
    float brightest() const { return top; }
    void bind(ID3D11Device* device, unsigned i, ID3D11Texture2D* texture) {
        winrt::check_hresult(device->CreateRenderTargetView(texture,nullptr,targets.at(i).put()));
    }
    // `width` includes the extra column of an odd source.
    void draw(ID3D11DeviceContext* context, ID3D11Texture2D* source, unsigned i, UINT width, UINT height) {
        winrt::com_ptr<ID3D11Device> device;
        winrt::com_ptr<ID3D11ShaderResourceView> view;
        context->GetDevice(device.put());
        winrt::check_hresult(device->CreateShaderResourceView(source,nullptr,view.put()));
        ID3D11RenderTargetView* target=targets.at(i).get();
        ID3D11ShaderResourceView* in=view.get();
        ID3D11Buffer* constants=values.get();
        ID3D11ShaderResourceView* none{};
        if (!fixed) {
            // Take the last answer only if it is there. Never wait for it.
            D3D11_MAPPED_SUBRESOURCE map{};
            if (asked && context->Map(answer.get(),0,D3D11_MAP_READ,D3D11_MAP_FLAG_DO_NOT_WAIT,&map)==S_OK) {
                const auto* seen=static_cast<const UINT*>(map.pData);
                goal=seen[1]>=8 ? std::clamp(seen[0]/1000.f,1.f,std::max(screen.peak/screen.white,1.f)) : 1;
                context->Unmap(answer.get(),0);
                asked=false;
            }
            // Quickly up, so a flash keeps its shape. Slowly down.
            top+=(goal-top)*(goal>top ? .12f : .012f);
            if (std::abs(goal-top)<.004f) top=goal;
        }
        struct { float white, top; UINT x, y; } data{screen.white,top,columns-1,rows-1};
        context->UpdateSubresource(values.get(),0,nullptr,&data,0,0);
        if (!fixed && !asked && drawn++%LOOK==0) {
            const UINT zero[4]{};
            ID3D11UnorderedAccessView *out=write.get(), *off{};
            context->ClearUnorderedAccessViewUint(out,zero);
            context->CSSetShader(meter.get(),nullptr,0);
            context->CSSetConstantBuffers(0,1,&constants);
            context->CSSetShaderResources(0,1,&in);
            context->CSSetUnorderedAccessViews(0,1,&out,nullptr);
            context->Dispatch((columns+63)/64,(rows+63)/64,1);
            context->CSSetUnorderedAccessViews(0,1,&off,nullptr);
            context->CSSetShaderResources(0,1,&none);
            context->CopyResource(answer.get(),found.get());
            asked=true;
        }
        const D3D11_VIEWPORT area{0,0,float(width),float(height),0,1};
        context->OMSetRenderTargets(1,&target,nullptr);
        context->OMSetBlendState(nullptr,nullptr,~0u);
        context->RSSetState(both.get());
        context->RSSetViewports(1,&area);
        context->IASetInputLayout(nullptr);
        context->IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
        context->VSSetShader(corner.get(),nullptr,0);
        context->PSSetShader(shader.get(),nullptr,0);
        context->PSSetConstantBuffers(0,1,&constants);
        context->PSSetShaderResources(0,1,&in);
        context->Draw(3,0);
        context->PSSetShaderResources(0,1,&none);
        context->OMSetRenderTargets(0,nullptr,nullptr);
        context->RSSetState(nullptr);
    }
};
