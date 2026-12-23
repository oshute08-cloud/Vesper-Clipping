// Offline P15-P17 control. A local synthetic chart is the only input.
#define NOMINMAX
#define VESPER_OFFLINE_CHART
#include <windows.h>
#include <d3d11.h>
#include <winrt/Windows.Graphics.Capture.h>
#include <winrt/Windows.Graphics.DirectX.Direct3D11.h>
#include <windows.graphics.directx.direct3d11.interop.h>
#include <filesystem>
#include <fstream>
#include <memory>
#include <stdexcept>
#include <vector>
namespace cap = winrt::Windows::Graphics::Capture;
using Tick = long long;
#include "conversion.h"
#include "stripes.h"

int wmain(int argc, wchar_t** argv) try {
    if (argc != 2) return 1;
    const std::filesystem::path dir(argv[1]);
    std::ifstream chart(dir / L"chart.bgra", std::ios::binary);
    std::vector<char> pixels(2560*1440*4);
    if (!chart.read(pixels.data(), pixels.size()) || chart.peek() != EOF)
        throw std::runtime_error("Expected one 2560x1440 BGRA chart");
    winrt::com_ptr<ID3D11Device> device;
    winrt::check_hresult(D3D11CreateDevice(nullptr, D3D_DRIVER_TYPE_HARDWARE, nullptr,
        D3D11_CREATE_DEVICE_BGRA_SUPPORT, nullptr, 0, D3D11_SDK_VERSION, device.put(), nullptr, nullptr));
    for (unsigned mode : {0u, 8u, 16u}) {
        const auto out = dir / (mode == 0 ? L"video" : mode == 8 ? L"cs8" : L"cs16");
        if (!std::filesystem::create_directory(out)) throw std::runtime_error("Chart output exists");
        Conversion gpu(device, 2560, 1440, false, 1, mode);
        StripeReader reader(device, 1);
        gpu.uploadChart(pixels.data(), 2560*4);
        gpu.submit(0);
        reader.stageGeometry(device, gpu.convertedTexture());
        if (gpu.finish() != 1) throw std::runtime_error("Incomplete chart conversion");
        reader.write(out);
    }
    return 0;
} catch (const winrt::hresult_error& e) {
    fwprintf(stderr, L"Chart error 0x%08x: %ls\n", unsigned(e.code().value), e.message().c_str());
    return 2;
} catch (const std::exception& e) {
    fprintf(stderr, "%s\n", e.what());
    return 2;
}
