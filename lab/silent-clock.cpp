// P07. Query a shared-mode silent render clock. No microphone or loopback.
#define NOMINMAX
#include <windows.h>
#include <mmdeviceapi.h>
#include <audioclient.h>
#include <wrl/client.h>
#include <cstdio>
#include <vector>
#include <memory>
#include <stdexcept>

using Microsoft::WRL::ComPtr;
using Tick = long long;
static Tick now() {
    LARGE_INTEGER t{};
    QueryPerformanceCounter(&t);
    return t.QuadPart;
}
static void check(HRESULT hr) { if (FAILED(hr)) throw hr; }
struct Row {
    Tick before, after;
    UINT64 position, stamp;
    HRESULT status;
    UINT32 padding;
};

static void probe(int seconds, const wchar_t* path) {
    ComPtr<IMMDeviceEnumerator> devices;
    check(CoCreateInstance(__uuidof(MMDeviceEnumerator), nullptr, CLSCTX_ALL,
                           IID_PPV_ARGS(&devices)));
    ComPtr<IMMDevice> output;
    check(devices->GetDefaultAudioEndpoint(eRender, eConsole, &output));
    ComPtr<IAudioClient> client;
    check(output->Activate(__uuidof(IAudioClient), CLSCTX_ALL, nullptr,
                           reinterpret_cast<void**>(client.GetAddressOf())));
    WAVEFORMATEX* raw{};
    check(client->GetMixFormat(&raw));
    std::unique_ptr<WAVEFORMATEX, decltype(&CoTaskMemFree)> format(raw, CoTaskMemFree);
    check(client->Initialize(AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_NOPERSIST,
                             1000000, 0, format.get(), nullptr));
    ComPtr<IAudioRenderClient> render;
    ComPtr<IAudioClock> clock;
    check(client->GetService(IID_PPV_ARGS(&render)));
    check(client->GetService(IID_PPV_ARGS(&clock)));
    UINT64 frequency{};
    UINT32 frames{};
    check(clock->GetFrequency(&frequency));
    check(client->GetBufferSize(&frames));
    auto silence = [&](UINT32 count) {
        if (!count) return;
        BYTE* ignored{};
        check(render->GetBuffer(count, &ignored));
        check(render->ReleaseBuffer(count, AUDCLNT_BUFFERFLAGS_SILENT));
    };
    LARGE_INTEGER qpc{};
    QueryPerformanceFrequency(&qpc);
    std::vector<Row> rows;
    rows.reserve(seconds*120);
    silence(frames);
    check(client->Start());
    const Tick end = now() + seconds*qpc.QuadPart;
    while (now() < end) {
        Sleep(10);
        Row r{};
        r.before = now();
        r.status = clock->GetPosition(&r.position, &r.stamp);
        r.after = now();
        check(r.status);
        check(client->GetCurrentPadding(&r.padding));
        if (r.padding > frames) throw std::runtime_error("Invalid render padding");
        silence(frames - r.padding);
        rows.push_back(r);
    }
    check(client->Stop());
    FILE* trace{};
    if (_wfopen_s(&trace, path, L"wx")) throw std::runtime_error("Cannot create clock trace");
    fprintf(trace,"before_qpc,after_qpc,position,stamp_100ns,status,padding\n");
    for (const auto& r : rows)
        fprintf(trace,"%lld,%lld,%llu,%llu,%ld,%u\n",r.before,r.after,r.position,
                r.stamp,r.status,r.padding);
    if (fclose(trace)) throw std::runtime_error("Cannot flush clock trace");
    printf("{\"qpc_hz\":%lld,\"position_hz\":%llu,\"mix_hz\":%lu,\"buffer_frames\":%u}\n",
           qpc.QuadPart,frequency,format->nSamplesPerSec,frames);
}

int wmain(int argc, wchar_t** argv) {
    if (argc != 3) return 1;
    const int seconds = _wtoi(argv[1]);
    if (seconds < 3 || seconds > 130) return 1;
    const HRESULT hr = CoInitializeEx(nullptr, COINIT_MULTITHREADED);
    if (FAILED(hr)) return 2;
    int result = 0;
    try {
        probe(seconds, argv[2]);
    } catch (HRESULT error) {
        fprintf(stderr, "Silent render clock failed 0x%08lx\n", error);
        result = 3;
    } catch (const std::exception& e) {
        fprintf(stderr, "%s\n", e.what());
        result = 4;
    }
    CoUninitialize();
    return result;
}
