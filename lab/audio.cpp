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
#include <string>
#include <initguid.h>
#include <functiondiscoverykeys_devpkey.h>
#include "audio_clock.h"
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

// Zero without Discord. `several` tells an unclear answer from none.
static DWORD discordRoot(bool* several=nullptr) {
    if (several) *several=false;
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
            if (root) { if (several) *several=true; return 0; }
            root=process.th32ProcessID;
        }
    }
    return root;
}

static ComPtr<IAudioClient> loopback(DWORD pid,bool everythingElse=false) {
    AUDIOCLIENT_ACTIVATION_PARAMS params{};
    params.ActivationType=AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK;
    params.ProcessLoopbackParams={pid,everythingElse ? PROCESS_LOOPBACK_MODE_EXCLUDE_TARGET_PROCESS_TREE
                                                     : PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE};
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

// Emit pairs of NUL-terminated UTF-16 strings. Enumeration never activates a mic.
static void inputs(bool onlyDefault) {
    ComPtr<IMMDeviceEnumerator> devices;
    check(CoCreateInstance(__uuidof(MMDeviceEnumerator),nullptr,CLSCTX_ALL,IID_PPV_ARGS(&devices)));
    ComPtr<IMMDeviceCollection> list;
    UINT count=1;
    if (!onlyDefault) {
        check(devices->EnumAudioEndpoints(eCapture,DEVICE_STATE_ACTIVE,&list));
        check(list->GetCount(&count));
    }
    for (UINT i=0;i<count;++i) {
        ComPtr<IMMDevice> device;
        if (onlyDefault) check(devices->GetDefaultAudioEndpoint(eCapture,eConsole,&device));
        else if (FAILED(list->Item(i,&device))) continue;
        LPWSTR id{};
        if (FAILED(device->GetId(&id))) continue;
        ComPtr<IPropertyStore> properties;
        PROPVARIANT label{};
        if (SUCCEEDED(device->OpenPropertyStore(STGM_READ,&properties)))
            properties->GetValue(PKEY_Device_FriendlyName,&label);
        auto name=label.vt==VT_LPWSTR && label.pwszVal ? label.pwszVal : id;
        fwrite(id,sizeof(wchar_t),wcslen(id)+1,stdout);
        fwrite(name,sizeof(wchar_t),wcslen(name)+1,stdout);
        PropVariantClear(&label);
        CoTaskMemFree(id);
    }
}

// PCM3 control packets cannot be mistaken for samples. A route may be
// disconnected while the other clients and the video buffer continue.
static void state(bool connected) {
    UINT64 message[]={0,0,0,connected?1ull:0ull,0,0};
    if (fwrite(message,1,sizeof(message),stdout)!=sizeof(message)||fflush(stdout))
        throw HRESULT_FROM_WIN32(ERROR_BROKEN_PIPE);
}

static void capture(const wchar_t* name,DWORD game,UINT64 birth,DWORD owner,DWORD supervisor,
                    std::wstring& discordPath) {
    Handle host(OpenProcess(SYNCHRONIZE,FALSE,owner),CloseHandle);
    Handle bridge(OpenProcess(SYNCHRONIZE,FALSE,supervisor),CloseHandle);
    Handle source(nullptr,CloseHandle);
    Handle event(CreateEventW(nullptr,FALSE,FALSE,nullptr),CloseHandle);
    if (!host||!bridge||!event) throw E_FAIL;
    ComPtr<IAudioClient> client;
    const bool mic=!wcscmp(name,L"Mic");
    // With no game open the Game route holds the sound of the PC. Discord has
    // its own route and its own switch, so it is always left out here.
    const bool everything=!wcscmp(name,L"Game") && !game;
    DWORD left=0;
    DWORD flags=AUDCLNT_STREAMFLAGS_EVENTCALLBACK|AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM|
                AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
    if (mic) {
        ComPtr<IMMDeviceEnumerator> devices;
        check(CoCreateInstance(__uuidof(MMDeviceEnumerator),nullptr,CLSCTX_ALL,IID_PPV_ARGS(&devices)));
        ComPtr<IMMDevice> input;
        wchar_t id[4096];
        DWORD size=GetEnvironmentVariableW(L"VESPER_MIC_ID",id,4096);
        if (!size || size>=4096) throw E_INVALIDARG;
        check(devices->GetDevice(id,&input));
        ComPtr<IMMEndpoint> endpoint;
        EDataFlow flow{};
        check(input.As(&endpoint));
        check(endpoint->GetDataFlow(&flow));
        if (flow!=eCapture) throw E_INVALIDARG;
        check(input->Activate(__uuidof(IAudioClient),CLSCTX_ALL,nullptr,
                              reinterpret_cast<void**>(client.GetAddressOf())));
    } else if (everything) {
        bool several=false;
        left=discordRoot(&several);
        if (several) throw E_FAIL;
        if (left) {
            source.reset(OpenProcess(SYNCHRONIZE,FALSE,left));
            if (!source) throw E_FAIL;
        }
        flags|=AUDCLNT_STREAMFLAGS_LOOPBACK;
        client=loopback(left ? left : supervisor,true);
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
        if (discord) {
            wchar_t path[32768];
            DWORD length=32768;
            if (!QueryFullProcessImageNameW(source.get(),0,path,&length) || discordRoot()!=pid)
                throw E_FAIL;
            if (discordPath.empty()) discordPath.assign(path,length);
            if (_wcsicmp(discordPath.c_str(),path)) throw E_ACCESSDENIED;
        }
        flags|=AUDCLNT_STREAMFLAGS_LOOPBACK;
        client=loopback(pid);
    }
    WAVEFORMATEX format{WAVE_FORMAT_PCM,2,48000,192000,4,16,0};
    check(client->Initialize(AUDCLNT_SHAREMODE_SHARED,flags,200000,0,&format,nullptr));
    check(client->SetEventHandle(event.get()));
    ComPtr<IAudioCaptureClient> reader;
    check(client->GetService(IID_PPV_ARGS(&reader)));
    HANDLE handles[]={host.get(),bridge.get(),event.get(),source.get()};
    std::vector<int16_t> block(48016*2);
    AudioClock clock;
    check(client->Start());
    state(true);
    auto looked=GetTickCount64();
    for (;;) {
        if (everything && GetTickCount64()-looked>1000) {
            looked=GetTickCount64();
            bool several=false;
            // Discord has just opened. Start again without it.
            if (discordRoot(&several)!=left || several) throw E_FAIL;
        }
        DWORD result=WaitForMultipleObjects(source?4:3,handles,FALSE,500);
        if (result==WAIT_TIMEOUT) {
            UINT32 padding{};
            if (mic) check(client->GetCurrentPadding(&padding));
            continue;
        }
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
            if (frames<=48000) {
                if (status&AUDCLNT_BUFFERFLAGS_SILENT) memset(block.data(),0,bytes);
                else if (data) memcpy(block.data(),data,bytes);
                else { memset(block.data(),0,bytes); status|=AUDCLNT_BUFFERFLAGS_TIMESTAMP_ERROR; }
            }
            check(reader->ReleaseBuffer(frames));
            if (frames>48000||!frames) throw E_FAIL;
            const UINT32 raw=frames;
            frames=clock.align(block,frames,position,qpc,status);
            if (!frames) continue;
            bytes=size_t(frames)*4;
            // Pass one absolute peak per packet. Widen before negating -32768.
            int peak=0;
            if (!(status&AUDCLNT_BUFFERFLAGS_SILENT)) {
                for (size_t i=0; i<2*size_t(frames); ++i) {
                    const int value=block[i];
                    const int magnitude=value<0 ? -value : value;
                    if (magnitude>peak) peak=magnitude;
                }
            }
            UINT64 header[]={qpc,position,UINT64(frames)|(UINT64(status)<<32),UINT64(peak),
                             raw,UINT64(clock.ppm())};
            if (fwrite(header,1,sizeof(header),stdout)!=sizeof(header)||
                fwrite(block.data(),1,bytes,stdout)!=bytes||fflush(stdout)) throw E_FAIL;
        }
    }
    client->Stop();
    if (source && WaitForSingleObject(source.get(),0)==WAIT_OBJECT_0) throw E_FAIL;
}
int wmain(int argc,wchar_t** argv) {
    if ((argc!=6 && argc!=2) || _setmode(_fileno(stdout),_O_BINARY)<0) return 1;
    if (FAILED(CoInitializeEx(nullptr,COINIT_MULTITHREADED))) return 1;
    int code=0;
    try {
        if (argc==2) {
            if (wcscmp(argv[1],L"--inputs") && wcscmp(argv[1],L"--default")) throw E_INVALIDARG;
            inputs(!wcscmp(argv[1],L"--default"));
        } else {
            DWORD owner=wcstoul(argv[4],nullptr,10), supervisor=wcstoul(argv[5],nullptr,10);
            Handle host(OpenProcess(SYNCHRONIZE,FALSE,owner),CloseHandle);
            Handle bridge(OpenProcess(SYNCHRONIZE,FALSE,supervisor),CloseHandle);
            HANDLE parents[]={host.get(),bridge.get()};
            if (!host||!bridge||fwrite("PCM3",1,4,stdout)!=4) throw E_FAIL;
            std::wstring discordPath;
            DWORD delay=500;
            while (WaitForMultipleObjects(2,parents,FALSE,0)==WAIT_TIMEOUT) {
                auto started=GetTickCount64();
                try {
                    capture(argv[1],wcstoul(argv[2],nullptr,10),_wcstoui64(argv[3],nullptr,10),
                            owner,supervisor,discordPath);
                    break;
                } catch (HRESULT hr) {
                    if (hr==E_ACCESSDENIED || hr==HRESULT_FROM_WIN32(ERROR_BROKEN_PIPE)) throw;
                    state(false);
                    if (GetTickCount64()-started>10000) delay=500;
                    if (WaitForMultipleObjects(2,parents,FALSE,delay)!=WAIT_TIMEOUT) break;
                    delay=std::min<DWORD>(delay*2,8000);
                }
            }
        }
    }
    catch (HRESULT hr) { fprintf(stderr,"WASAPI %08lx\n",static_cast<unsigned long>(hr));code=2; }
    CoUninitialize();
    return code;
}
