// Several files that read like one, for Windows' player. The pieces come from
// strip.rs: ranges of the originals, and of an index kept in memory.
#pragma once
#include <windows.h>
#include <mfapi.h>
#include <mfidl.h>
#include <mferror.h>
#include <algorithm>
#include <atomic>
#include <cstdint>
#include <cstring>
#include <mutex>
#include <string>
#include <vector>
#include <wrl/client.h>

namespace joined {
struct Piece { int64_t file; uint64_t from, length; };

// The number of bytes from a finished read, handed from BeginRead to EndRead.
class Count final : public IUnknown {
    std::atomic<ULONG> refs{1};
public:
    const ULONG bytes;
    explicit Count(ULONG n) : bytes(n) {}
    HRESULT STDMETHODCALLTYPE QueryInterface(REFIID id, void** out) override {
        *out=id==__uuidof(IUnknown) ? this : nullptr;
        if (!*out) return E_NOINTERFACE;
        AddRef();
        return S_OK;
    }
    ULONG STDMETHODCALLTYPE AddRef() override { return ++refs; }
    ULONG STDMETHODCALLTYPE Release() override {
        const auto left=--refs;
        if (!left) delete this;
        return left;
    }
};

class Stream final : public IMFByteStream {
    std::atomic<ULONG> refs{1};
    std::vector<BYTE> data;
    std::vector<HANDLE> files;
    std::vector<Piece> pieces;
    std::vector<uint64_t> starts;
    std::mutex guard;
    uint64_t at{}, end{};

    ~Stream() { for (auto f:files) CloseHandle(f); }
    // Fills as much as there is. Only for a caller that holds the lock.
    HRESULT fetch(BYTE* out, ULONG count, ULONG& done) {
        done=0;
        while (done<count && at<end) {
            const auto i=size_t(std::upper_bound(starts.begin(),starts.end(),at)-starts.begin())-1;
            const auto& p=pieces[i];
            const uint64_t skip=at-starts[i], from=p.from+skip;
            DWORD now=DWORD(std::min<uint64_t>(count-done,p.length-skip));
            if (p.file<0) std::memcpy(out+done,&data[size_t(from)],now);
            else {
                OVERLAPPED place{};
                place.Offset=DWORD(from);
                place.OffsetHigh=DWORD(from>>32);
                DWORD got{};
                if (!ReadFile(files[size_t(p.file)],out+done,now,&got,&place) || !got)
                    return MF_E_NET_READ;  // Shorter than it was, or gone.
                now=got;
            }
            done+=now;
            at+=now;
        }
        return S_OK;
    }
public:
    static HRESULT make(const BYTE* bytes, size_t size, const wchar_t* const* names, int count,
                        const Piece* list, int length, IMFByteStream** out) {
        Microsoft::WRL::ComPtr<Stream> s;
        s.Attach(new(std::nothrow) Stream);
        if (!s) return E_OUTOFMEMORY;
        s->data.assign(bytes,bytes+size);
        for (int i=0;i<count;++i) {
            const HANDLE file=CreateFileW(names[i],GENERIC_READ,FILE_SHARE_READ|FILE_SHARE_DELETE,nullptr,
                                          OPEN_EXISTING,FILE_FLAG_RANDOM_ACCESS,nullptr);
            if (file==INVALID_HANDLE_VALUE) return HRESULT_FROM_WIN32(GetLastError());
            s->files.push_back(file);
        }
        for (int i=0;i<length;++i) {
            const auto& p=list[i];
            if (p.file>=count || (p.file<0 && p.from+p.length>size)) return E_INVALIDARG;
            s->pieces.push_back(p);
            s->starts.push_back(s->end);
            s->end+=p.length;
        }
        *out=s.Detach();
        return S_OK;
    }
    HRESULT STDMETHODCALLTYPE QueryInterface(REFIID id, void** out) override {
        if (id!=__uuidof(IUnknown) && id!=__uuidof(IMFByteStream)) { *out=nullptr; return E_NOINTERFACE; }
        *out=static_cast<IMFByteStream*>(this);
        AddRef();
        return S_OK;
    }
    ULONG STDMETHODCALLTYPE AddRef() override { return ++refs; }
    ULONG STDMETHODCALLTYPE Release() override {
        const auto left=--refs;
        if (!left) delete this;
        return left;
    }
    HRESULT STDMETHODCALLTYPE GetCapabilities(DWORD* out) override {
        *out=MFBYTESTREAM_IS_READABLE|MFBYTESTREAM_IS_SEEKABLE;
        return S_OK;
    }
    HRESULT STDMETHODCALLTYPE GetLength(QWORD* out) override { *out=end; return S_OK; }
    HRESULT STDMETHODCALLTYPE SetLength(QWORD) override { return E_NOTIMPL; }
    HRESULT STDMETHODCALLTYPE GetCurrentPosition(QWORD* out) override {
        const std::lock_guard lock(guard);
        *out=at;
        return S_OK;
    }
    HRESULT STDMETHODCALLTYPE SetCurrentPosition(QWORD to) override {
        const std::lock_guard lock(guard);
        at=std::min<uint64_t>(to,end);
        return S_OK;
    }
    HRESULT STDMETHODCALLTYPE IsEndOfStream(BOOL* out) override {
        const std::lock_guard lock(guard);
        *out=at>=end;
        return S_OK;
    }
    HRESULT STDMETHODCALLTYPE Read(BYTE* out, ULONG count, ULONG* done) override {
        const std::lock_guard lock(guard);
        ULONG got{};
        const auto hr=fetch(out,count,got);
        if (done) *done=got;
        return hr;
    }
    // Local files answer at once, so there is nothing to wait for.
    HRESULT STDMETHODCALLTYPE BeginRead(BYTE* out, ULONG count, IMFAsyncCallback* told, IUnknown* state) override {
        ULONG got{};
        const auto hr=Read(out,count,&got);
        Microsoft::WRL::ComPtr<Count> bytes;
        bytes.Attach(new(std::nothrow) Count(got));
        if (!bytes) return E_OUTOFMEMORY;
        Microsoft::WRL::ComPtr<IMFAsyncResult> result;
        const auto made=MFCreateAsyncResult(bytes.Get(),told,state,&result);
        if (FAILED(made)) return made;
        result->SetStatus(hr);
        return MFInvokeCallback(result.Get());
    }
    HRESULT STDMETHODCALLTYPE EndRead(IMFAsyncResult* result, ULONG* done) override {
        Microsoft::WRL::ComPtr<IUnknown> bytes;
        const auto hr=result->GetObject(&bytes);
        *done=SUCCEEDED(hr) ? static_cast<Count*>(bytes.Get())->bytes : 0;
        return FAILED(hr) ? hr : result->GetStatus();
    }
    HRESULT STDMETHODCALLTYPE Write(const BYTE*, ULONG, ULONG*) override { return E_NOTIMPL; }
    HRESULT STDMETHODCALLTYPE BeginWrite(const BYTE*, ULONG, IMFAsyncCallback*, IUnknown*) override { return E_NOTIMPL; }
    HRESULT STDMETHODCALLTYPE EndWrite(IMFAsyncResult*, ULONG*) override { return E_NOTIMPL; }
    HRESULT STDMETHODCALLTYPE Seek(MFBYTESTREAM_SEEK_ORIGIN origin, LONGLONG by, DWORD, QWORD* now) override {
        const std::lock_guard lock(guard);
        const int64_t to=(origin==msoBegin ? 0 : int64_t(at))+by;
        if (to<0) return E_INVALIDARG;
        at=std::min<uint64_t>(uint64_t(to),end);
        if (now) *now=at;
        return S_OK;
    }
    HRESULT STDMETHODCALLTYPE Flush() override { return S_OK; }
    HRESULT STDMETHODCALLTYPE Close() override { return S_OK; }
};
}
