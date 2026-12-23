// One WASAPI route per helper. No default render endpoint fallback.
#define NOMINMAX
#include <windows.h>
#include <mmdeviceapi.h>
#include <audioclient.h>
#include <audioclientactivationparams.h>
#include <tlhelp32.h>
#include <wrl.h>
#include <cstdio>
#include <cstdint>
#include <io.h>
#include <fcntl.h>
#include <vector>
#include <memory>
using namespace Microsoft::WRL;
using Handle = std::unique_ptr<void,decltype(&CloseHandle)>;
static void check(HRESULT result) { if (FAILED(result)) throw result; }

class Activation final : public RuntimeClass<RuntimeClassFlags<ClassicCom>,
        IActivateAudioInterfaceCompletionHandler, FtmBase> {
public:
    Handle done{CreateEventW(nullptr,TRUE,FALSE,nullptr),CloseHandle};
    ComPtr<IAudioClient> client;
    HRESULT result=E_FAIL;
    HRESULT STDMETHODCALLTYPE ActivateCompleted(IActivateAudioInterfaceAsyncOperation* op) override {
        ComPtr<IUnknown> object;
        HRESULT hr=E_FAIL;
        result=op->GetActivateResult(&hr,&object);
        if (SUCCEEDED(result)) result=hr;
        if (SUCCEEDED(result)) result=object ? object.As(&client) : E_POINTER;
        SetEvent(done.get());
        return S_OK;
    }
};

static DWORD discordRoot() {
    Handle list(CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS,0),CloseHandle);
    PROCESSENTRY32W item{};
    item.dwSize=sizeof(item);
    std::vector<PROCESSENTRY32W> matches;
    if (Process32FirstW(list.get(),&item)) do {
        if (!_wcsicmp(item.szExeFile,L"Discord.exe")) matches.push_back(item);
    } while(Process32NextW(list.get(),&item));
    DWORD root=0;
    for (auto& process:matches) {
        bool child=false;
        for (auto& parent:matches) if (parent.th32ProcessID==process.th32ParentProcessID) child=true;
        if (!child) {
            if (root) return 0;
            root=process.th32ProcessID;
        }
    }
    return root;
}

static ComPtr<IAudioClient> loopback(DWORD pid) {
    AUDIOCLIENT_ACTIVATION_PARAMS params{};
    params.ActivationType=AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK;
    params.ProcessLoopbackParams={pid,PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE};
    PROPVARIANT value{};
    value.vt=VT_BLOB;
    value.blob={sizeof(params),reinterpret_cast<BYTE*>(&params)};
    auto callback=Make<Activation>();
    if (!callback || !callback->done) throw E_OUTOFMEMORY;
    ComPtr<IActivateAudioInterfaceAsyncOperation> op;
    check(ActivateAudioInterfaceAsync(VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK,__uuidof(IAudioClient),
                                      &value,callback.Get(),&op));
    if (WaitForSingleObject(callback->done.get(),4000)!=WAIT_OBJECT_0) throw E_FAIL;
    check(callback->result);
    return callback->client;
}

static void capture(const wchar_t* name,DWORD game,UINT64 birth,DWORD owner,DWORD supervisor) {
    Handle host(OpenProcess(SYNCHRONIZE,FALSE,owner),CloseHandle);
    Handle bridge(OpenProcess(SYNCHRONIZE,FALSE,supervisor),CloseHandle);
    Handle source(nullptr,CloseHandle);
    Handle event(CreateEventW(nullptr,FALSE,FALSE,nullptr),CloseHandle);
    if (!host||!bridge||!event) throw E_FAIL;
    ComPtr<IAudioClient> client;
    const bool mic=!wcscmp(name,L"Mic");
    DWORD flags=AUDCLNT_STREAMFLAGS_EVENTCALLBACK|AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM|
                AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
    if (mic) {
        ComPtr<IMMDeviceEnumerator> devices;
        check(CoCreateInstance(__uuidof(MMDeviceEnumerator),nullptr,CLSCTX_ALL,IID_PPV_ARGS(&devices)));
        ComPtr<IMMDevice> input;
        check(devices->GetDefaultAudioEndpoint(eCapture,eConsole,&input));
        check(input->Activate(__uuidof(IAudioClient),CLSCTX_ALL,nullptr,
                              reinterpret_cast<void**>(client.GetAddressOf())));
    } else {
        const bool discord=!wcscmp(name,L"Discord");
        if (!discord && wcscmp(name,L"Game")) throw E_INVALIDARG;
        DWORD pid=discord ? discordRoot() : game;
        if (!pid || (discord && pid==game)) throw E_INVALIDARG;
        source.reset(OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION|SYNCHRONIZE,FALSE,pid));
        FILETIME created{},exit{},kernel{},user{};
        if (!source || !GetProcessTimes(source.get(),&created,&exit,&kernel,&user)) throw E_FAIL;
        if (!discord && ((UINT64(created.dwHighDateTime)<<32)|created.dwLowDateTime)!=birth)
            throw E_FAIL;
        if (discord && discordRoot()!=pid) throw E_FAIL;
        flags|=AUDCLNT_STREAMFLAGS_LOOPBACK;
        client=loopback(pid);
    }
    WAVEFORMATEX format{WAVE_FORMAT_PCM,2,48000,192000,4,16,0};
    check(client->Initialize(AUDCLNT_SHAREMODE_SHARED,flags,200000,0,&format,nullptr));
    check(client->SetEventHandle(event.get()));
    ComPtr<IAudioCaptureClient> reader;
    check(client->GetService(IID_PPV_ARGS(&reader)));
    HANDLE handles[]={host.get(),bridge.get(),event.get(),source.get()};
    std::vector<int16_t> block(48000*2);
    check(client->Start());
    if (fwrite("PCM2",1,4,stdout)!=4 || fflush(stdout)) throw E_FAIL;
    for (;;) {
        DWORD result=WaitForMultipleObjects(source?4:3,handles,FALSE,500);
        if (result==WAIT_TIMEOUT) continue;
        if (result!=WAIT_OBJECT_0+2) break;
        for (;;) {
            UINT32 frames{};
            check(reader->GetNextPacketSize(&frames));
            if (!frames) break;
            DWORD status{};
            BYTE* data{};
            UINT64 position{},qpc{};
            check(reader->GetBuffer(&data,&frames,&status,&position,&qpc));
            size_t bytes=size_t(frames)*4;
            if (frames<=block.size()/2) {
                if (status&AUDCLNT_BUFFERFLAGS_SILENT) memset(block.data(),0,bytes);
                else if (data) memcpy(block.data(),data,bytes);
                else { memset(block.data(),0,bytes); status|=AUDCLNT_BUFFERFLAGS_TIMESTAMP_ERROR; }
            }
            check(reader->ReleaseBuffer(frames));
            if (frames>block.size()/2||!frames) throw E_FAIL;
            // Pass one absolute peak per packet. Widen before negating -32768.
            int peak=0;
            if (!(status&AUDCLNT_BUFFERFLAGS_SILENT)) {
                for (size_t i=0; i<2*size_t(frames); ++i) {
                    const int value=block[i];
                    const int magnitude=value<0 ? -value : value;
                    if (magnitude>peak) peak=magnitude;
                }
            }
            UINT64 header[]={qpc,position,UINT64(frames)|(UINT64(status)<<32),UINT64(peak)};
            if (fwrite(header,1,sizeof(header),stdout)!=sizeof(header)||
                fwrite(block.data(),1,bytes,stdout)!=bytes||fflush(stdout)) throw E_FAIL;
        }
    }
    client->Stop();
}
int wmain(int argc,wchar_t** argv) {
    if (argc!=6 || _setmode(_fileno(stdout),_O_BINARY)<0) return 1;
    if (FAILED(CoInitializeEx(nullptr,COINIT_MULTITHREADED))) return 1;
    int code=0;
    try { capture(argv[1],wcstoul(argv[2],nullptr,10),_wcstoui64(argv[3],nullptr,10),
                  wcstoul(argv[4],nullptr,10),wcstoul(argv[5],nullptr,10)); }
    catch (HRESULT hr) { fprintf(stderr,"WASAPI %08lx\n",static_cast<unsigned long>(hr));code=2; }
    CoUninitialize();
    return code;
}
